use std::fs;
use std::path::Path;

use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// Пишет файл через временный файл в той же папке и атомарный rename,
/// чтобы при сбое исходный файл не оказался повреждённым.
pub fn write_atomic(path: &Path, data: &[u8]) -> AppResult<()> {
    use std::io::Write;

    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::invalid("Некорректный путь"))?;

    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(file_name);
    tmp_name.push(format!(".tmp-{}", Uuid::new_v4()));
    let tmp = dir.join(tmp_name);

    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        fs::rename(&tmp, path)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }

    result.map_err(|e| AppError::new("io", format!("Не удалось записать файл {}: {e}", path.display())))
}
