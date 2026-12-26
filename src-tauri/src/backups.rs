use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use chrono::{NaiveDateTime, Utc};
use keepass::db::{Database, fields};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::AppState;
use crate::error::{AppError, AppResult};
use crate::vault::VaultKey;

pub(crate) const DEFAULT_RETENTION: usize = 10;
const MIN_RETENTION: usize = 1;
const MAX_RETENTION: usize = 50;
pub(crate) const BACKUP_DIRECTORY: &str = ".passmanager-backups";
const STAMP_FORMAT: &str = "%Y%m%dT%H%M%S%.9fZ";
const MAX_PREVIEW_ENTRIES: usize = 100;
const MAX_PREVIEW_TITLE_CHARS: usize = 200;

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
    let (_, hash) = backup_stamp_and_hash(name)?;
    Some(hash)
}

fn backup_stamp_and_hash(name: &str) -> Option<(NaiveDateTime, &str)> {
    let (prefix, hash) = name.strip_suffix(".kdbx")?.rsplit_once('-')?;
    let (stamp, uuid) = prefix.split_once('-')?;
    let created = NaiveDateTime::parse_from_str(stamp, STAMP_FORMAT).ok()?;
    let parsed = Uuid::parse_str(uuid).ok()?;
    (created.format(STAMP_FORMAT).to_string() == stamp
        && parsed.get_version_num() == 4
        && parsed.hyphenated().to_string() == uuid
        && hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some((created, hash))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupInfo {
    id: String,
    created_at: i64,
    size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupPreview {
    group_count: usize,
    entry_count: usize,
    titles: Vec<Option<String>>,
}

#[tauri::command(async)]
pub(crate) fn list_backups(
    state: State<'_, AppState>,
    vault_id: String,
) -> AppResult<Vec<BackupInfo>> {
    let path = state.registry().path_of(&vault_id)?;
    list_at(&path)
}

#[tauri::command(async)]
pub(crate) fn preview_backup(
    state: State<'_, AppState>,
    vault_id: String,
    backup_id: String,
    password: Option<String>,
    key_file_path: Option<String>,
) -> AppResult<BackupPreview> {
    let password = password.map(Zeroizing::new);
    let (path, generation) = backup_scope(&state, &vault_id)?;
    let (_, db) = open_backup(
        &path,
        &backup_id,
        password,
        key_file_path.as_deref().map(Path::new),
    )?;
    state.registry().check_generation(&vault_id, generation)?;
    Ok(summarize(&db))
}

#[tauri::command(async)]
pub(crate) fn restore_backup(
    state: State<'_, AppState>,
    vault_id: String,
    backup_id: String,
    path: String,
    password: Option<String>,
    key_file_path: Option<String>,
) -> AppResult<()> {
    let password = password.map(Zeroizing::new);
    let (vault_path, generation) = backup_scope(&state, &vault_id)?;
    let dest = restore_destination(Path::new(&path))?;
    let (data, _) = open_backup(
        &vault_path,
        &backup_id,
        password,
        key_file_path.as_deref().map(Path::new),
    )?;
    state.ensure_unlinked_destination(&dest)?;
    let registry = state.registry();
    registry.check_generation(&vault_id, generation)?;
    write_restored_copy(&dest, &registry.paths(), &data)
}

fn backup_scope(state: &AppState, vault_id: &str) -> AppResult<(PathBuf, Uuid)> {
    let registry = state.registry();
    Ok((registry.path_of(vault_id)?, registry.generation(vault_id)?))
}

fn open_directory(vault: &Path) -> io::Result<Directory> {
    let name = vault
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    Directory::open(crate::fsutil::parent_dir(vault))?
        .open_child(OsStr::new(BACKUP_DIRECTORY), false)?
        .open_child(name, false)
}

pub(crate) fn list_at(vault: &Path) -> AppResult<Vec<BackupInfo>> {
    let directory = match open_directory(vault) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result.map_err(backup_io_error)?,
    };
    let _lock = directory.lock().map_err(backup_io_error)?;
    let mut names = directory.names().map_err(backup_io_error)?;
    names.sort_unstable_by(|a, b| b.cmp(a));
    Ok(names
        .into_iter()
        .filter_map(|name| {
            let id = name.to_str()?;
            let (stamp, _) = backup_stamp_and_hash(id)?;
            let file = directory.read_file(&name).ok()?;
            Some(BackupInfo {
                id: id.to_owned(),
                created_at: stamp.and_utc().timestamp(),
                size: file.metadata().ok()?.len(),
            })
        })
        .collect())
}

fn backup_io_error(error: io::Error) -> AppError {
    match error.kind() {
        io::ErrorKind::WouldBlock => AppError::new("backup_busy", "Папка резервных копий занята."),
        io::ErrorKind::NotFound => {
            AppError::new("backup_missing", "Резервная копия больше недоступна.")
        }
        _ => AppError::new(
            "backup_unavailable",
            "Не удалось прочитать резервные копии.",
        ),
    }
}

fn open_backup(
    vault: &Path,
    id: &str,
    password: Option<Zeroizing<String>>,
    key_file: Option<&Path>,
) -> AppResult<(Vec<u8>, Database)> {
    let hash = backup_hash(id)
        .ok_or_else(|| AppError::invalid("Некорректный идентификатор резервной копии."))?;
    let data = {
        let directory = open_directory(vault).map_err(backup_io_error)?;
        let _lock = directory.lock().map_err(backup_io_error)?;
        let mut file = directory
            .read_file(OsStr::new(id))
            .map_err(backup_io_error)?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(backup_io_error)?;
        data
    };
    // Проверяем те же байты, которые будем расшифровывать и записывать при восстановлении.
    if crate::sync::sha256_hex(&data) != hash {
        return Err(AppError::new(
            "backup_changed",
            "Содержимое резервной копии изменилось.",
        ));
    }
    let key = VaultKey::from_factors(password, key_file)?;
    let db = Database::parse(&data, key.database_key())?;
    Ok((data, db))
}

fn summarize(db: &Database) -> BackupPreview {
    let mut titles = Vec::new();
    let mut groups = vec![db.root().id()];
    while titles.len() < MAX_PREVIEW_ENTRIES {
        let Some(id) = groups.pop() else { break };
        let Some(group) = db.group(id) else { continue };
        titles.extend(
            group
                .entries()
                .take(MAX_PREVIEW_ENTRIES - titles.len())
                .map(|entry| {
                    entry
                        .fields
                        .get(fields::TITLE)
                        .filter(|value| !value.is_protected() && !value.is_empty())
                        .map(|value| value.get().chars().take(MAX_PREVIEW_TITLE_CHARS).collect())
                }),
        );
        let offset = groups.len();
        groups.extend(group.groups().map(|child| child.id()));
        groups[offset..].reverse();
    }
    titles.sort_unstable();
    BackupPreview {
        group_count: db.num_groups(),
        entry_count: db.num_entries(),
        titles,
    }
}

fn restore_destination(path: &Path) -> AppResult<PathBuf> {
    let dest = crate::commands::resolve_dest(path)?;
    let kdbx = dest
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("kdbx"));
    let managed_directory = dest
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(BACKUP_DIRECTORY));
    if !kdbx || managed_directory {
        return Err(AppError::invalid(
            "Выберите отдельный файл .kdbx для восстановления.",
        ));
    }
    Ok(dest)
}

fn write_restored_copy(dest: &Path, vault_paths: &[PathBuf], data: &[u8]) -> AppResult<()> {
    if vault_paths.iter().any(|path| crate::fsutil::same_destination(path, dest)) || dest.symlink_metadata().is_ok() {
        return Err(AppError::new(
            "backup_destination_exists",
            "Выберите имя нового файла.",
        ));
    }
    crate::fsutil::write_new(dest, data).map_err(|_| {
        if dest.symlink_metadata().is_ok() {
            AppError::new("backup_destination_exists", "Выберите имя нового файла.")
        } else {
            AppError::new(
                "backup_restore_failed",
                "Не удалось записать восстановленную копию.",
            )
        }
    })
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
        self.open_child(name, true)
    }

    fn open_child(self, name: &OsStr, create: bool) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, mkdirat, openat};
        use std::os::unix::fs::MetadataExt;

        if create {
            match mkdirat(&self.file, name, Mode::from_bits_truncate(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(error) => return Err(error.into()),
            }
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
        if create {
            self.sync()?;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use keepass::{config::KdfConfig, db::Value};

    fn backup(vault: &Path) -> PathBuf {
        let mut config = crate::vault::new_database_config();
        config.kdf_config = KdfConfig::Aes { rounds: 2 };
        let mut db = Database::with_config(config);
        db.root_mut().add_entry().edit(|entry| {
            entry.set_unprotected(fields::TITLE, "Public title");
            entry.set_unprotected(fields::USERNAME, "private-login");
            entry.set_protected(fields::PASSWORD, "private-password");
            entry.set_unprotected(fields::NOTES, "private-note");
            entry.add_attachment(
                "private-attachment",
                Value::Unprotected(b"private-data".to_vec()),
            );
        });
        db.root_mut()
            .add_entry()
            .set_protected(fields::TITLE, "private-title");
        let mut encrypted = Vec::new();
        db.save(&mut encrypted, VaultKey::new("old-password").database_key())
            .unwrap();
        PendingBackup::create(vault, &encrypted, &crate::sync::sha256_hex(&encrypted), 10)
            .unwrap()
            .complete()
    }

    #[test]
    fn managed_backups_remain_accessible_at_startup_after_loss_of_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("lost.kdbx");
        let mut registry = crate::vault::Registry::default();
        assert!(registry.add_saved_path(&path).is_err());
        backup(&path);
        assert!(registry.add(&path).is_err());
        let row = registry.add_saved_path(&path).unwrap();
        assert!(row.locked && row.missing && !row.dirty && !row.can_save);
        assert_eq!(list_at(&registry.path_of(&row.id).unwrap()).unwrap().len(), 1);
    }

    #[test]
    fn only_managed_files_are_listed_and_a_verified_restore_preserves_the_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault.kdbx");
        assert!(list_at(&vault).unwrap().is_empty());
        assert!(!dir.path().join(BACKUP_DIRECTORY).exists());
        let original = backup(&vault);
        let active = b"active vault";
        fs::write(&vault, active).unwrap();
        fs::write(original.with_file_name("other.kdbx"), b"unrelated file").unwrap();
        backup(&dir.path().join("second.kdbx"));

        let rows = list_at(&vault).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.id, original.file_name().unwrap().to_str().unwrap());
        assert_eq!(row.size, original.metadata().unwrap().len());
        assert_eq!(
            row.created_at,
            backup_stamp_and_hash(&row.id)
                .unwrap()
                .0
                .and_utc()
                .timestamp()
        );
        let pass = |value: &str| Some(Zeroizing::new(value.to_owned()));
        assert_eq!(
            open_backup(&vault, &row.id, pass("new-password"), None)
                .unwrap_err()
                .code,
            "wrong_password"
        );
        let (bytes, db) = open_backup(&vault, &row.id, pass("old-password"), None).unwrap();
        assert_eq!(
            serde_json::to_value(summarize(&db)).unwrap(),
            serde_json::json!({"groupCount": 1, "entryCount": 2, "titles": [null, "Public title"]})
        );
        let dest = restore_destination(&dir.path().join("restored.kdbx")).unwrap();
        assert!(restore_destination(&original.with_file_name("restored.kdbx")).is_err());
        assert!(restore_destination(&dest.with_extension("txt")).is_err());
        assert_eq!(
            write_restored_copy(&vault, std::slice::from_ref(&vault), &bytes)
                .unwrap_err()
                .code,
            "backup_destination_exists"
        );
        let missing_vault = dir.path().join("missing.kdbx");
        assert_eq!(
            write_restored_copy(&missing_vault, std::slice::from_ref(&missing_vault), &bytes)
                .unwrap_err()
                .code,
            "backup_destination_exists"
        );
        write_restored_copy(&dest, std::slice::from_ref(&vault), &bytes).unwrap();
        assert_eq!(
            write_restored_copy(&dest, &[], b"new data")
                .unwrap_err()
                .code,
            "backup_destination_exists"
        );
        assert_eq!(fs::read(&dest).unwrap(), fs::read(&original).unwrap());
        assert_eq!(fs::read(&vault).unwrap(), active);
    }

    #[test]
    fn stale_bytes_invalid_ids_and_busy_directories_fail_safely() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault.kdbx");
        let original = backup(&vault);
        let id = original.file_name().unwrap().to_str().unwrap();
        let check = |name: &str| {
            open_backup(
                &vault,
                name,
                Some(Zeroizing::new("old-password".into())),
                None,
            )
        };
        for invalid in [
            format!("../{id}"),
            original.to_string_lossy().to_string(),
            id.to_uppercase(),
        ] {
            assert_eq!(check(&invalid).unwrap_err().code, "invalid_input");
        }
        let directory = open_directory(&vault).unwrap();
        let held = directory.lock().unwrap();
        assert_eq!(list_at(&vault).unwrap_err().code, "backup_busy");
        assert_eq!(check(id).unwrap_err().code, "backup_busy");
        drop(held);
        fs::write(&original, b"tampered").unwrap();
        assert_eq!(check(id).unwrap_err().code, "backup_changed");
        fs::remove_file(&original).unwrap();
        assert_eq!(check(id).unwrap_err().code, "backup_missing");
    }

    #[test]
    fn a_backup_with_a_key_file_requires_the_original_factors() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault.kdbx");
        let keyfile = dir.path().join("vault.key");
        fs::write(&keyfile, [5_u8; 32]).unwrap();
        let key = VaultKey::from_factors(Some(Zeroizing::new("password".into())), Some(&keyfile))
            .unwrap();
        let mut config = crate::vault::new_database_config();
        config.kdf_config = KdfConfig::Aes { rounds: 2 };
        let mut encrypted = Vec::new();
        Database::with_config(config)
            .save(&mut encrypted, key.database_key())
            .unwrap();
        let file =
            PendingBackup::create(&vault, &encrypted, &crate::sync::sha256_hex(&encrypted), 10)
                .unwrap()
                .complete();
        let id = file.file_name().unwrap().to_str().unwrap();
        let password = || Some(Zeroizing::new("password".into()));
        assert!(open_backup(&vault, id, password(), None).is_err());
        assert!(open_backup(&vault, id, None, Some(&keyfile)).is_err());
        assert!(open_backup(&vault, id, password(), Some(&keyfile)).is_ok());
        fs::write(&keyfile, [4_u8; 32]).unwrap();
        assert!(open_backup(&vault, id, password(), Some(&keyfile)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn backup_symlinks_and_dangling_restore_destinations_are_rejected() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault.kdbx");
        let original = backup(&vault);
        let external = dir.path().join("external.kdbx");
        fs::rename(&original, &external).unwrap();
        symlink(&external, &original).unwrap();
        assert!(list_at(&vault).unwrap().is_empty());
        assert!(
            open_backup(
                &vault,
                original.file_name().unwrap().to_str().unwrap(),
                Some(Zeroizing::new("old-password".into())),
                None
            )
            .is_err()
        );
        let restored = dir.path().join("restored.kdbx");
        let missing = dir.path().join("missing.kdbx");
        symlink(&missing, &restored).unwrap();
        assert_eq!(
            write_restored_copy(&restored, &[], b"data")
                .unwrap_err()
                .code,
            "backup_destination_exists"
        );
        assert!(!missing.exists());
        let backup_dir = dir.path().join(BACKUP_DIRECTORY);
        let moved = dir.path().join("moved");
        fs::rename(&backup_dir, &moved).unwrap();
        symlink(&moved, &backup_dir).unwrap();
        assert_eq!(list_at(&vault).unwrap_err().code, "backup_unavailable");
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

    fn child(self, name: &OsStr) -> io::Result<Self> {
        self.open_child(name, true)
    }

    fn open_child(mut self, name: &OsStr, create: bool) -> io::Result<Self> {
        let path = self.path.join(name);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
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
