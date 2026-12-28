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
    SilentIfIdle,
    UserInitiated,
}

pub trait CredentialStore: Send + Sync {
    fn get(&self, key: &str, interaction: Interaction) -> AppResult<Option<String>>;
    fn set(&self, key: &str, value: &str) -> AppResult<()>;
    fn set_silent(&self, _key: &str, _value: &str) -> AppResult<()> {
        Err(access_error(Interaction::Silent))
    }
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

    fn write(&self, key: &str, value: &str, interaction: Interaction) -> AppResult<()> {
        with_keychain(interaction, || {
            let entry = self.entry_for_write(key, interaction).map_err(|e| {
                AppError::new(
                    "keyring",
                    format!("Не удалось обратиться к хранилищу ключей: {e}"),
                )
            })?;
            entry.set_password(value).map_err(|e| {
                AppError::new(
                    "keyring",
                    format!("Не удалось сохранить в хранилище ключей: {e}"),
                )
            })
        })
    }

    fn entry_for_write(
        &self,
        key: &str,
        _interaction: Interaction,
    ) -> keyring::Result<keyring::Entry> {
        #[cfg(target_os = "windows")]
        if _interaction == Interaction::SilentIfIdle {
            // Снимок пар браузера должен оставаться на этом компьютере.
            if keyring::Entry::store_status().is_err() {
                return Err(keyring::Error::NoDefaultStore);
            }
            let modifiers = HashMap::from([("persistence", "Local")]);
            let inner = keyring_core::Entry::new_with_modifiers(&self.service, key, &modifiers)?;
            return Ok(keyring::Entry { inner });
        }
        keyring::Entry::new(&self.service, key)
    }
}

// Keychain Services меняет режим диалогов на уровне процесса. Не даём
// параллельному чтению, записи или удалению попасть под чужой режим.
#[cfg(target_os = "macos")]
static KEYCHAIN_ACCESS: Mutex<()> = Mutex::new(());

#[cfg(target_os = "macos")]
fn with_keychain<T>(
    interaction: Interaction,
    action: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    use security_framework::os::macos::keychain::SecKeychain;
    let _access = if interaction == Interaction::SilentIfIdle {
        use std::sync::TryLockError;
        match KEYCHAIN_ACCESS.try_lock() {
            Ok(lock) => lock,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(access_error(interaction)),
        }
    } else {
        KEYCHAIN_ACCESS.lock().unwrap_or_else(|e| e.into_inner())
    };
    let blocked = |_| access_error(Interaction::Silent);
    let _guard = if interaction != Interaction::UserInitiated
        && SecKeychain::user_interaction_allowed().map_err(blocked)?
    {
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
    if cfg!(target_os = "macos") && interaction != Interaction::UserInitiated {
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
            let entry =
                keyring::Entry::new(&self.service, key).map_err(|_| access_error(interaction))?;
            match entry.get_password() {
                Ok(value) => Ok(Some(value)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(_) => Err(access_error(interaction)),
            }
        })
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        self.write(key, value, Interaction::UserInitiated)
    }

    fn set_silent(&self, key: &str, value: &str) -> AppResult<()> {
        self.write(key, value, Interaction::SilentIfIdle)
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
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned())
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn set_silent(&self, key: &str, value: &str) -> AppResult<()> {
        self.set(key, value)
    }

    fn delete(&self, key: &str) {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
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
        assert_eq!(
            store.get("k", Interaction::Silent).unwrap().as_deref(),
            Some("v")
        );
        store.delete("k");
        assert!(store.get("k", Interaction::Silent).unwrap().is_none());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn silent_write_replaces_roaming_credential_with_local_credential() {
        struct TestCredential(KeyringStore);

        impl Drop for TestCredential {
            fn drop(&mut self) {
                self.0.delete("pairings");
            }
        }

        let service = format!("dev.passmanager.test.{}", uuid::Uuid::new_v4());
        let credential = TestCredential(KeyringStore::new(&service));
        let store = &credential.0;
        let entry = keyring::Entry::new(&service, "pairings").unwrap();

        store.set("pairings", "old").unwrap();
        assert_eq!(
            entry.inner.get_attributes().unwrap()["persistence"],
            "Enterprise"
        );
        store.set_silent("pairings", "new").unwrap();
        assert_eq!(
            entry.inner.get_attributes().unwrap()["persistence"],
            "Local"
        );
        assert_eq!(
            store
                .get("pairings", Interaction::Silent)
                .unwrap()
                .as_deref(),
            Some("new")
        );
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
