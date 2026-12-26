use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::backups::PendingBackup;
use crate::error::{AppError, AppResult};
use crate::sync::sha256_hex;

/// Both paths have canonical parents. The destination itself may no longer exist.
pub(crate) fn same_destination(left: &Path, right: &Path) -> bool {
    left == right || (cfg!(any(target_os = "macos", windows))
        && left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase())
}

/// Пишет файл через временный файл в той же папке и атомарный rename,
/// чтобы при сбое исходный файл не оказался повреждённым.
pub fn write_atomic(path: &Path, data: &[u8]) -> AppResult<()> {
    write(path, data, |temp| {
        if let Ok(meta) = fs::metadata(path) {
            let _ = fs::set_permissions(temp, meta.permissions());
        }
        fs::rename(temp, path)?;
        Ok(())
    })
}

pub fn check_file(path: &Path, expected: &str) -> AppResult<()> {
    check_hash(&file_sha256(&open_source(path)?)?, expected)
}

pub(crate) fn file_sha256(mut file: &File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            return Ok(hex::encode(digest.finalize()));
        }
        digest.update(&buffer[..length]);
    }
}

fn check_hash(actual: &str, expected: &str) -> AppResult<()> {
    if actual != expected {
        return Err(AppError::new(
            "external_change",
            "Файл изменён другим приложением. Сохраните изменения в отдельную копию.",
        ));
    }
    Ok(())
}

fn open_source(path: &Path) -> AppResult<File> {
    #[cfg(unix)]
    let file: File = {
        use rustix::fs::{Mode, OFlags, open};
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from)?
        .into()
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_SHARE_READ_WRITE: u32 = 3;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        let file = OpenOptions::new()
            .read(true)
            // Удерживаем текущий файл по тому же пути до окончания резервного копирования.
            .share_mode(FILE_SHARE_READ_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(AppError::invalid("Некорректный путь к базе"));
        }
        file
    };
    if !file.metadata()?.is_file() {
        return Err(AppError::invalid("Некорректный путь к базе"));
    }
    Ok(file)
}

pub fn replace_vault_checked(
    path: &Path,
    data: &[u8],
    expected: &str,
    retention: usize,
) -> AppResult<Option<PathBuf>> {
    replace_vault_checked_with(path, data, expected, retention, || Ok(()))
}

pub(crate) fn replace_vault_checked_with(
    path: &Path,
    data: &[u8],
    expected: &str,
    retention: usize,
    before_replace: impl FnOnce() -> AppResult<()>,
) -> AppResult<Option<PathBuf>> {
    let current = open_source(path)?;
    current
        .try_lock()
        .map_err(|_| AppError::new("busy", "Файл занят другим приложением"))?;
    let mut before = Vec::new();
    (&current).read_to_end(&mut before)?;
    check_hash(&sha256_hex(&before), expected)?;
    if before == data {
        return Ok(None);
    }

    write(path, data, |temp| {
        let backup = PendingBackup::create(path, &before, expected, retention)?;
        drop(before);
        let _ = fs::set_permissions(temp, current.metadata()?.permissions());
        before_replace()?;
        // Перепроверяем после записи копии: другой процесс мог заменить файл через rename.
        #[cfg(unix)]
        check_file(path, expected)?;
        #[cfg(windows)]
        {
            // Windows не разрешает читать заблокированный файл через второй дескриптор.
            // Дескриптор запрещает перемещение файла, пока не закончится проверка.
            check_hash(&file_sha256(&current)?, expected)?;
            drop(current);
        }
        fs::rename(temp, path)?;
        Ok(Some(backup.complete()))
    })
}

pub fn write_new(path: &Path, data: &[u8]) -> AppResult<()> {
    write(path, data, |temp| {
        fs::hard_link(temp, path)?;
        Ok(())
    })
}

pub(crate) fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub(crate) fn sync_parent(path: &Path) -> bool {
    #[cfg(unix)]
    return File::open(parent_dir(path)).and_then(|directory| directory.sync_all()).is_ok();
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

fn write<T>(path: &Path, data: &[u8], commit: impl FnOnce(&Path) -> AppResult<T>) -> AppResult<T> {
    if path.file_name().is_none() {
        return Err(AppError::invalid("Некорректный путь"));
    }
    let temp = parent_dir(path).join(format!(".passmanager-tmp-{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.write(true).create_new(true).open(&temp)?;

    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        commit(&temp)
    })();
    let _ = fs::remove_file(&temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &[u8] = include_bytes!("../tests/fixtures/keepassxc31.kdbx");

    fn encrypted_revision(name: &str) -> Vec<u8> {
        use keepass::{Database, DatabaseKey, config::KdfConfig};
        let mut config = crate::vault::new_database_config();
        config.kdf_config = KdfConfig::Aes { rounds: 10 };
        let mut db = Database::with_config(config);
        db.meta.database_name = Some(name.into());
        let mut bytes = Vec::new();
        db.save(&mut bytes, DatabaseKey::new().with_password("test"))
            .unwrap();
        bytes
    }

    #[test]
    fn checked_replacement_skips_stale_noop_and_busy_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, ORIGINAL).unwrap();
        let hash = sha256_hex(ORIGINAL);
        assert_eq!(
            replace_vault_checked(&path, ORIGINAL, &hash, 1).unwrap(),
            None
        );
        let update = encrypted_revision("Next");
        assert_eq!(
            replace_vault_checked(&path, &update, "stale", 1)
                .unwrap_err()
                .code,
            "external_change"
        );
        let other = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        other.try_lock().unwrap();
        assert_eq!(
            replace_vault_checked(&path, &update, &hash, 1)
                .unwrap_err()
                .code,
            "busy"
        );
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        drop(other);
        assert_eq!(fs::read(&path).unwrap(), ORIGINAL);
        let backup = replace_vault_checked(&path, &update, &hash, 1)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), update);
        assert_eq!(fs::read(backup).unwrap(), ORIGINAL);
    }

    #[test]
    fn rotation_preserves_unmanaged_files_and_edited_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, ORIGINAL).unwrap();
        let second = encrypted_revision("Second");
        let third = encrypted_revision("Third");
        let fourth = encrypted_revision("Fourth");
        let edited = replace_vault_checked(&path, &second, &sha256_hex(ORIGINAL), 1)
            .unwrap()
            .unwrap();
        fs::write(&edited, &fourth).unwrap();
        let user_copy = edited.with_file_name("manual.kdbx");
        fs::write(&user_copy, ORIGINAL).unwrap();
        let before_third = replace_vault_checked(&path, &third, &sha256_hex(&second), 1)
            .unwrap()
            .unwrap();
        let before_fourth = replace_vault_checked(&path, &fourth, &sha256_hex(&third), 1)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(edited).unwrap(), fourth);
        assert_eq!(fs::read(user_copy).unwrap(), ORIGINAL);
        assert!(!before_third.exists());
        assert_eq!(fs::read(before_fourth).unwrap(), third);
    }

    #[test]
    fn backup_failure_preserves_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, ORIGINAL).unwrap();
        fs::write(dir.path().join(".passmanager-backups"), b"unrelated").unwrap();
        let update = encrypted_revision("Next");
        assert_eq!(
            replace_vault_checked(&path, &update, &sha256_hex(ORIGINAL), 1)
                .unwrap_err()
                .code,
            "backup_failed"
        );
        assert_eq!(fs::read(&path).unwrap(), ORIGINAL);
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn backups_do_not_follow_redirected_directory() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, ORIGINAL).unwrap();
        symlink(outside.path(), dir.path().join(".passmanager-backups")).unwrap();
        let update = encrypted_revision("Next");
        assert_eq!(
            replace_vault_checked(&path, &update, &sha256_hex(ORIGINAL), 1)
                .unwrap_err()
                .code,
            "backup_failed"
        );
        assert_eq!(fs::read(&path).unwrap(), ORIGINAL);
        assert_eq!(outside.path().read_dir().unwrap().count(), 0);
    }
}
