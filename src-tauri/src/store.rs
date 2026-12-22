use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Список путей к базам, которые показываются в сайдбаре (без каких-либо секретов).
#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    vaults: Vec<String>,
}

pub fn load(path: &Path) -> Vec<PathBuf> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_str::<StoreFile>(&raw) else {
        return Vec::new();
    };
    file.vaults.into_iter().map(PathBuf::from).collect()
}

pub fn save(path: &Path, vaults: &[PathBuf]) {
    let _ = save_checked(path, vaults);
}

pub(crate) fn save_checked(path: &Path, vaults: &[PathBuf]) -> crate::error::AppResult<()> {
    let file = StoreFile {
        vaults: vaults
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(&file)
        .map_err(|_| crate::error::AppError::internal("Не удалось записать список баз"))?;
    crate::fsutil::write_atomic(path, json.as_bytes())
}
