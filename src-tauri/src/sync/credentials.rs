//! Хранение учётных данных синхронизации.
//!
//! Токен устройства и `export_key` (из него выводится ключ шифрования названий)
//! лежат в системном хранилище ключей. Для тестов и отладки есть хранилище в памяти.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    Silent,
    UserInitiated,
}

pub trait CredentialStore: Send + Sync {
    fn get(&self, key: &str, interaction: Interaction) -> AppResult<Option<String>>;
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

// Keychain Services меняет режим диалогов на уровне процесса. Не даём
// параллельному чтению, записи или удалению попасть под чужой режим.
#[cfg(target_os = "macos")]
static KEYCHAIN_ACCESS: Mutex<()> = Mutex::new(());

#[cfg(target_os = "macos")]
fn with_keychain<T>(interaction: Interaction, action: impl FnOnce() -> AppResult<T>) -> AppResult<T> {
    use security_framework::os::macos::keychain::SecKeychain;
    let _access = KEYCHAIN_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    let blocked = |_| access_error(Interaction::Silent);
    let _guard = if interaction == Interaction::Silent && SecKeychain::user_interaction_allowed().map_err(blocked)? {
        Some(SecKeychain::disable_user_interaction().map_err(blocked)?)
    } else {
        None
    };
    action()
}

#[cfg(not(target_os = "macos"))]
fn with_keychain<T>(_: Interaction, action: impl FnOnce() -> AppResult<T>) -> AppResult<T> {
    action()
}

fn access_error(interaction: Interaction) -> AppError {
    if cfg!(target_os = "macos") && interaction == Interaction::Silent {
        return AppError::new(
            "keyring_locked",
            "Для синхронизации нужен доступ к связке ключей. Откройте «Облако».",
        );
    }
    AppError::new("keyring", "Не удалось получить доступ к хранилищу ключей")
}

impl CredentialStore for KeyringStore {
    fn get(&self, key: &str, interaction: Interaction) -> AppResult<Option<String>> {
        with_keychain(interaction, || {
            let entry = keyring::Entry::new(&self.service, key).map_err(|_| access_error(interaction))?;
            match entry.get_password() {
                Ok(value) => Ok(Some(value)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(_) => Err(access_error(interaction)),
            }
        })
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        with_keychain(Interaction::UserInitiated, || {
            let entry = keyring::Entry::new(&self.service, key)
                .map_err(|e| AppError::new("keyring", format!("Не удалось обратиться к хранилищу ключей: {e}")))?;
            entry
                .set_password(value)
                .map_err(|e| AppError::new("keyring", format!("Не удалось сохранить в хранилище ключей: {e}")))
        })
    }

    fn delete(&self, key: &str) {
        let _ = with_keychain(Interaction::UserInitiated, || {
            if let Ok(entry) = keyring::Entry::new(&self.service, key) {
                let _ = entry.delete_credential();
            }
            Ok(())
        });
    }
}

/// Хранилище в памяти: для тестов и запуска без доступа к системному хранилищу ключей.
#[derive(Default)]
pub struct MemoryStore {
    values: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryStore {
    fn get(&self, key: &str, _: Interaction) -> AppResult<Option<String>> {
        Ok(self.values.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned())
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
        assert!(store.get("k", Interaction::Silent).unwrap().is_none());
        store.set("k", "v").expect("сохранение");
        assert_eq!(store.get("k", Interaction::Silent).unwrap().as_deref(), Some("v"));
        store.delete("k");
        assert!(store.get("k", Interaction::Silent).unwrap().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn silent_keychain_access_restores_previous_mode_even_on_error() {
        use security_framework::os::macos::keychain::SecKeychain;
        let before = SecKeychain::user_interaction_allowed().unwrap();
        let result = with_keychain(Interaction::Silent, || {
            assert!(!SecKeychain::user_interaction_allowed().unwrap());
            Err::<(), _>(AppError::new("test", "Отменено"))
        });
        assert_eq!(result.unwrap_err().code, "test");
        assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), before);
    }
}
