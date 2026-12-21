use std::fs;
use std::path::Path;

use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// Пишет файл через временный файл в той же папке и атомарный rename,
/// чтобы при сбое исходный файл не оказался повреждённым.
pub fn write_atomic(path: &Path, data: &[u8]) -> AppResult<()> {
    write(path, data, None, false)
}

pub fn check_file(path: &Path, expected: &str) -> AppResult<()> {
    check_contents(&fs::File::open(path)?, expected)
}

fn check_contents(mut file: &fs::File, expected: &str) -> AppResult<()> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if crate::sync::sha256_hex(&bytes) != expected {
        return Err(AppError::new(
            "external_change",
            "Файл изменён другим приложением. Сохраните изменения в отдельную копию.",
        ));
    }
    Ok(())
}

pub fn replace_checked(path: &Path, data: &[u8], expected: &str) -> AppResult<()> {
    write(path, data, Some(expected), false)
}

pub fn write_new(path: &Path, data: &[u8]) -> AppResult<()> {
    write(path, data, None, true)
}

fn write(path: &Path, data: &[u8], expected: Option<&str>, exclusive: bool) -> AppResult<()> {
    use std::io::Write;

    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let file_name = path.file_name().ok_or_else(|| AppError::invalid("Некорректный путь"))?;

    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(file_name);
    tmp_name.push(format!(".tmp-{}", Uuid::new_v4()));
    let tmp = dir.join(tmp_name);

    let result = (|| -> AppResult<()> {
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.write(true).create_new(true).open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        drop(file);
        if exclusive {
            fs::hard_link(&tmp, path)?;
            let _ = fs::remove_file(&tmp);
            return Ok(());
        }
        let _lock = if let Some(hash) = expected {
            let current = fs::File::open(path)?;
            current
                .try_lock()
                .map_err(|_| AppError::new("busy", "Файл занят другим приложением"))?;
            // На Windows LockFileEx запрещает чтение через второй дескриптор.
            #[cfg(windows)]
            check_contents(&current, hash)?;
            // На Unix проверяем именно текущий файл по пути на случай подмены через rename.
            #[cfg(not(windows))]
            check_file(path, hash)?;
            Some(current)
        } else {
            None
        };
        fs::rename(&tmp, path)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }

    result
}

#[test]
fn checked_replace_respects_another_lock_and_succeeds_after_release() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.kdbx");
    fs::write(&path, b"before").unwrap();
    let hash = crate::sync::sha256_hex(b"before");
    let other = fs::File::open(&path).unwrap();
    other.try_lock().unwrap();
    assert_eq!(replace_checked(&path, b"blocked", &hash).unwrap_err().code, "busy");
    drop(other);
    replace_checked(&path, b"after", &hash).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"after");
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}
