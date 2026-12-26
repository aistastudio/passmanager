use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::AppState;
use crate::error::{AppError, AppResult};

pub(crate) const DEFAULT_RETENTION: usize = 10;
const MIN_RETENTION: usize = 1;
const MAX_RETENTION: usize = 50;
const BACKUP_DIRECTORY: &str = ".passmanager-backups";
const STAMP_FORMAT: &str = "%Y%m%dT%H%M%S%.9fZ";

#[derive(Deserialize, Serialize)]
struct Settings {
    retention: usize,
}

fn settings_path(store_path: Option<&Path>) -> Option<PathBuf> {
    Some(store_path?.with_file_name("backups.json"))
}

pub(crate) fn load_retention(store_path: Option<&Path>) -> usize {
    settings_path(store_path)
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
        .map(|settings| settings.retention)
        .filter(|retention| (MIN_RETENTION..=MAX_RETENTION).contains(retention))
        .unwrap_or(DEFAULT_RETENTION)
}

impl AppState {
    pub(crate) fn backup_retention(&self) -> usize {
        *self
            .backup_retention
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

#[tauri::command]
pub(crate) fn get_backup_retention(state: State<'_, AppState>) -> usize {
    state.backup_retention()
}

#[tauri::command(async)]
pub(crate) fn set_backup_retention(state: State<'_, AppState>, retention: usize) -> AppResult<()> {
    if !(MIN_RETENTION..=MAX_RETENTION).contains(&retention) {
        return Err(AppError::invalid(
            "Число резервных копий должно быть от 1 до 50.",
        ));
    }
    let mut current = state
        .backup_retention
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(path) = settings_path(state.store_path.as_deref()) {
        let bytes = serde_json::to_vec(&Settings { retention })
            .map_err(|_| AppError::internal("Не удалось сохранить настройки резервных копий."))?;
        let save = || -> AppResult<()> {
            fs::create_dir_all(crate::fsutil::parent_dir(&path))?;
            crate::fsutil::write_atomic(&path, &bytes)
        };
        save().map_err(|_| {
            AppError::new(
                "backup_settings",
                "Не удалось сохранить настройки резервных копий.",
            )
        })?;
    }
    *current = retention;
    Ok(())
}

pub(crate) struct PendingBackup {
    directory: Directory,
    _lock: File,
    name: String,
    retention: usize,
}

impl PendingBackup {
    pub(crate) fn create(
        path: &Path,
        data: &[u8],
        hash: &str,
        retention: usize,
    ) -> AppResult<Self> {
        use keepass::{Database, DatabaseVersion};

        let mut reader = data;
        if !matches!(
            Database::get_version(&mut reader),
            Ok(DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(_))
        ) {
            return Err(AppError::new(
                "bad_format",
                "Файл не является базой KeePass (.kdbx)",
            ));
        }
        let file_name = path
            .file_name()
            .ok_or_else(|| AppError::invalid("Некорректный путь к базе"))?;
        let result = Self::write(
            crate::fsutil::parent_dir(path),
            file_name,
            data,
            hash,
            retention,
        );
        result.map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                return AppError::new("busy", "Файл занят другим приложением");
            }
            AppError::new("backup_failed", "Не удалось создать резервную копию базы.")
        })
    }

    fn write(
        parent: &Path,
        vault: &OsStr,
        data: &[u8],
        hash: &str,
        retention: usize,
    ) -> io::Result<Self> {
        let directory = Directory::open(parent)?
            .child(OsStr::new(BACKUP_DIRECTORY))?
            .child(vault)?;
        let lock = directory.lock()?;
        let name = format!(
            "{}-{}-{hash}.kdbx",
            Utc::now().format(STAMP_FORMAT),
            Uuid::new_v4()
        );
        // A random exclusive name also works on removable drives without
        // hard links. The original remains intact until this copy is synced.
        let destination = OsStr::new(&name);
        let mut file = directory.create_file(destination)?;
        if let Err(error) = file.write_all(data).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = directory.remove(destination);
            return Err(error);
        }
        drop(file);
        directory.sync()?;
        Ok(Self {
            directory,
            _lock: lock,
            name,
            retention,
        })
    }

    pub(crate) fn complete(self) -> PathBuf {
        // Замена уже произошла. Если очистка не удалась, старые копии остаются до следующего сохранения.
        if let Err(error) = self.prune() {
            eprintln!("Passmanager could not prune local KDBX backups: {error}");
        }
        self.directory.path.join(&self.name)
    }

    fn prune(&self) -> io::Result<()> {
        let mut names = self.directory.names()?;
        names.sort_unstable_by(|a, b| b.cmp(a));
        let mut remaining = self.retention.saturating_sub(1);
        for name in names {
            let Some(name) = name.to_str() else { continue };
            let Some(hash) = backup_hash(name) else {
                continue;
            };
            if name == self.name {
                continue;
            }
            let name = OsStr::new(name);
            let Ok(file) = self.directory.read_file(name) else {
                continue;
            };
            if remaining > 0 {
                remaining -= 1;
                continue;
            }
            // Сохраняем файлы, если их содержимое изменилось после создания копии.
            if crate::fsutil::file_sha256(&file)? == hash {
                drop(file);
                self.directory.remove(name)?;
            }
        }
        Ok(())
    }
}

fn backup_hash(name: &str) -> Option<&str> {
    let (prefix, hash) = name.strip_suffix(".kdbx")?.rsplit_once('-')?;
    let (stamp, uuid) = prefix.split_once('-')?;
    NaiveDateTime::parse_from_str(stamp, STAMP_FORMAT).ok()?;
    let parsed = Uuid::parse_str(uuid).ok()?;
    (parsed.get_version_num() == 4
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(hash)
}

struct Directory {
    file: File,
    path: PathBuf,
    #[cfg(windows)]
    ancestors: Vec<File>,
}

#[cfg(unix)]
impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, open};
        let file = open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self {
            file: file.into(),
            path: path.to_path_buf(),
        })
    }

    fn child(self, name: &OsStr) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, mkdirat, openat};
        use std::os::unix::fs::MetadataExt;

        match mkdirat(&self.file, name, Mode::from_bits_truncate(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => (),
            Err(error) => return Err(error.into()),
        }
        let file: File = openat(
            &self.file,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        let meta = file.metadata()?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        self.sync()?;
        Ok(Self {
            file,
            path: self.path.join(name),
        })
    }

    fn open_file(&self, name: &OsStr, flags: rustix::fs::OFlags) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags, openat};
        let file: File = openat(
            &self.file,
            name,
            flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )?
        .into();
        if !file.metadata()?.is_file() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(file)
    }

    fn lock(&self) -> io::Result<File> {
        use rustix::fs::OFlags;
        let file = self.open_file(OsStr::new(".lock"), OFlags::RDWR | OFlags::CREATE)?;
        file.try_lock()?;
        Ok(file)
    }

    fn create_file(&self, name: &OsStr) -> io::Result<File> {
        use rustix::fs::OFlags;
        self.open_file(name, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL)
    }

    fn read_file(&self, name: &OsStr) -> io::Result<File> {
        self.open_file(name, rustix::fs::OFlags::RDONLY)
    }

    fn names(&self) -> io::Result<Vec<OsString>> {
        use std::os::unix::ffi::OsStringExt;
        rustix::fs::Dir::read_from(&self.file)?
            .map(|entry| Ok(OsString::from_vec(entry?.file_name().to_bytes().to_vec())))
            .collect()
    }

    fn remove(&self, name: &OsStr) -> io::Result<()> {
        rustix::fs::unlinkat(&self.file, name, rustix::fs::AtFlags::empty())?;
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }
}

#[cfg(windows)]
impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        let file = Self::directory_handle(path)?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
            ancestors: Vec::new(),
        })
    }

    fn directory_handle(path: &Path) -> io::Result<File> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_SHARE_READ_WRITE: u32 = 3;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        // Исключаем junction/symlink и запрещаем перемещение папки, пока открыт дескриптор.
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(file)
    }

    fn child(mut self, name: &OsStr) -> io::Result<Self> {
        let path = self.path.join(name);
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        let file = Self::directory_handle(&path)?;
        self.ancestors.push(self.file);
        Ok(Self {
            file,
            path,
            ancestors: self.ancestors,
        })
    }

    fn open_file(&self, name: &OsStr, options: &mut fs::OpenOptions) -> io::Result<File> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        let path = self.path.join(name);
        let file = options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(file)
    }

    fn lock(&self) -> io::Result<File> {
        let file = self.open_file(
            OsStr::new(".lock"),
            fs::OpenOptions::new().read(true).write(true).create(true),
        )?;
        file.try_lock()?;
        Ok(file)
    }

    fn create_file(&self, name: &OsStr) -> io::Result<File> {
        self.open_file(name, fs::OpenOptions::new().write(true).create_new(true))
    }

    fn read_file(&self, name: &OsStr) -> io::Result<File> {
        self.open_file(name, fs::OpenOptions::new().read(true))
    }

    fn names(&self) -> io::Result<Vec<OsString>> {
        self.path
            .read_dir()?
            .map(|entry| Ok(entry?.file_name()))
            .collect()
    }

    fn remove(&self, name: &OsStr) -> io::Result<()> {
        fs::remove_file(self.path.join(name))
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}
