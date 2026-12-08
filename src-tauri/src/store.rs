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
    let file = StoreFile {
        vaults: vaults
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
    };
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(&file) {
        let _ = fs::write(path, json);
    }
}
