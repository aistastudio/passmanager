//! Хранение учётных данных синхронизации.
//!
//! Токен устройства и `export_key` (из него выводится ключ шифрования названий)
//! лежат в системном хранилище ключей. Для тестов и отладки есть хранилище в памяти.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::{AppError, AppResult};

pub trait CredentialStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> AppResult<()>;
    fn delete(&self, key: &str);
}

/// Системное хранилище ключей: связка ключей macOS, Credential Manager Windows, Secret Service.
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, key: &str) -> Option<String> {
        keyring::Entry::new(&self.service, key).ok()?.get_password().ok()
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| AppError::new("keyring", format!("Не удалось обратиться к хранилищу ключей: {e}")))?;
        entry
            .set_password(value)
            .map_err(|e| AppError::new("keyring", format!("Не удалось сохранить в хранилище ключей: {e}")))
    }

    fn delete(&self, key: &str) {
        if let Ok(entry) = keyring::Entry::new(&self.service, key) {
            let _ = entry.delete_credential();
        }
    }
}

/// Хранилище в памяти: для тестов и запуска без доступа к системному хранилищу ключей.
#[derive(Default)]
pub struct MemoryStore {
    values: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        self.values.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) {
        self.values.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let store = MemoryStore::default();
        assert!(store.get("k").is_none());
        store.set("k", "v").expect("сохранение");
        assert_eq!(store.get("k").as_deref(), Some("v"));
        store.delete("k");
        assert!(store.get("k").is_none());
    }
}
