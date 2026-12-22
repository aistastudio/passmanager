//! Локальное состояние синхронизации: адрес сервера, аккаунт и привязки баз.
//!
//! Секретов здесь нет: токен устройства и ключ шифрования названий лежат
//! в системном хранилище ключей (`credentials`, `session`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::fsutil::write_atomic;
use crate::sync::engine::MergeReport;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub user_id: String,
    pub email: String,
    /// Идентификатор устройства в аккаунте: нужен для выхода.
    pub device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncState {
    pub server_url: Option<String>,
    pub device_id: String,
    pub account: Option<Account>,
    /// Ключ — идентификатор базы в приложении (абсолютный путь к файлу).
    pub vaults: BTreeMap<String, VaultSync>,
    pub inactive: BTreeMap<String, BTreeMap<String, VaultSync>>,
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
    /// Предупреждения последней синхронизации (не ошибка).
    pub last_warning: Option<String>,
    pub merge: Option<MergeReport>,
    pub conflict_copy: Option<String>,
    /// Метаданные последней успешной проверки сервера. Старая версия состояния их не содержит.
    pub remote_revision: Option<i64>,
    pub last_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_check_error: Option<String>,
}

impl SyncState {
    fn owner(&self, user: &str) -> String {
        format!("{}|{user}", self.server_url.as_deref().unwrap_or_default())
    }

    pub fn sign_out(&mut self) {
        let links = std::mem::take(&mut self.vaults);
        if let Some(account) = self.account.take() {
            self.inactive.insert(self.owner(&account.user_id), links);
        }
    }

    pub fn sign_in(&mut self, account: Account) {
        self.sign_out();
        self.vaults = self.inactive.remove(&self.owner(&account.user_id)).unwrap_or_default();
        self.account = Some(account);
    }

    /// Загружает состояние; при первом запуске выдаёт новый идентификатор устройства.
    pub fn load(path: &Path) -> Self {
        let mut state = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<SyncState>(&raw).ok())
            .unwrap_or_default();
        if state.account.is_none() {
            state.vaults.clear();
        }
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

// Только подсказки для интерфейса. Запись и синхронизация всегда проверяют
// настоящие байты, даже если время и размер файла не изменились.
#[derive(Default)]
pub struct StatusCache(std::sync::Mutex<BTreeMap<PathBuf, CachedHash>>);

struct CachedHash {
    modified: std::time::SystemTime,
    len: u64,
    hash: String,
}

impl StatusCache {
    pub fn hash(&self, path: &Path) -> std::io::Result<String> {
        use sha2::{Digest, Sha256};
        let meta = path.metadata()?;
        let modified = meta.modified()?;
        let len = meta.len();
        if let Some(hit) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(path)
            && hit.modified == modified
            && hit.len == len
        {
            return Ok(hit.hash.clone());
        }
        let mut file = std::fs::File::open(path)?;
        let mut digest = Sha256::new();
        use std::io::Read;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
        }
        let hash = hex::encode(digest.finalize());
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(
            path.to_owned(),
            CachedHash {
                modified,
                len,
                hash: hash.clone(),
            },
        );
        Ok(hash)
    }
}

#[test]
fn status_cache_invalidates_on_change_or_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.kdbx");
    let cache = StatusCache::default();
    std::fs::write(&path, b"old").unwrap();
    let first = cache.hash(&path).unwrap();
    assert_eq!(first, cache.hash(&path).unwrap());
    std::fs::write(&path, b"changed").unwrap();
    assert_ne!(first, cache.hash(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
    assert!(cache.hash(&path).is_err());
}

#[test]
#[ignore = "manual timing on three 32 MiB files"]
fn measure_status_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache = StatusCache::default();
    let paths = ["a", "b", "c"].map(|name| dir.path().join(name));
    for path in &paths {
        std::fs::File::create(path).unwrap().set_len(32 << 20).unwrap();
    }
    for phase in ["cold", "warm"] {
        let start = std::time::Instant::now();
        for path in &paths {
            cache.hash(path).unwrap();
        }
        eprintln!("{phase} {:?}", start.elapsed());
    }
}
