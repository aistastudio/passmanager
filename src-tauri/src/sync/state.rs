//! Локальное состояние синхронизации. Секретов баз здесь нет; на этапе 0
//! здесь же лежит общий токен сервера — на следующих этапах он переедет
//! в системное хранилище ключей.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::fsutil::write_atomic;
use crate::sync::engine::MergeReport;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncState {
    pub server_url: Option<String>,
    pub token: Option<String>,
    pub device_id: String,
    /// Ключ — идентификатор базы в приложении (абсолютный путь к файлу).
    pub vaults: BTreeMap<String, VaultSync>,
}

/// Что известно о привязке одной базы к облаку.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VaultSync {
    /// Идентификатор базы на сервере.
    pub vault_id: String,
    /// Последняя известная ревизия сервера.
    pub base_revision: i64,
    /// SHA-256 локального файла, соответствующего `base_revision`.
    pub synced_sha256: String,
    pub name: String,
    pub last_action: Option<String>,
    pub last_error: Option<String>,
    /// Предупреждения последней синхронизации (например, о записях, изменённых с обеих сторон).
    pub last_warning: Option<String>,
    pub merge: Option<MergeReport>,
    pub conflict_copy: Option<String>,
}

impl SyncState {
    /// Загружает состояние; при первом запуске выдаёт новый идентификатор устройства.
    pub fn load(path: &Path) -> Self {
        let mut state = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<SyncState>(&raw).ok())
            .unwrap_or_default();
        if state.device_id.is_empty() {
            state.device_id = Uuid::new_v4().to_string();
        }
        state
    }

    pub fn save(&self, path: &Path) -> AppResult<()> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::internal(format!("Не удалось сериализовать состояние синхронизации: {e}")))?;
        write_atomic(path, json.as_bytes())
    }
}

pub fn default_path(config_dir: &Path) -> PathBuf {
    config_dir.join("sync.json")
}
