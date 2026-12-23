//! Сессия аккаунта на устройстве: токен устройства, `export_key` и публичный ключ сервера.
//!
//! Всё это хранится в системном хранилище ключей и привязано к адресу сервера.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use passmanager_sync_protocol::meta;

use crate::error::{AppError, AppResult};
use crate::sync::credentials::{CredentialStore, Interaction};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone)]
pub struct Session {
    pub server_url: String,
    /// Долгоживущий токен устройства: обновляет токен доступа.
    pub device_token: String,
    /// Ключ, из которого выводится ключ шифрования названий.
    pub export_key: Vec<u8>,
    /// Публичный ключ сервера, полученный при регистрации: сверяется при входе.
    pub server_public_key: Option<Vec<u8>>,
}

fn key(kind: &str, server_url: &str) -> String {
    format!("{kind}|{server_url}")
}

impl Drop for Session {
    fn drop(&mut self) {
        self.device_token.zeroize();
        self.export_key.zeroize();
    }
}

/// Держим в памяти только сеанс, явно разрешённый пользователем, либо
/// отказ. Фоновые запросы не переспрашивают после отмены диалога.
#[derive(Default)]
pub(crate) struct SessionAccess {
    current: Option<(String, String, String, AppResult<Session>)>,
}

impl SessionAccess {
    pub fn reset(&mut self) {
        self.current = None;
    }

    pub fn read(
        &mut self,
        store: &dyn CredentialStore,
        url: &str,
        user: &str,
        device: &str,
        interaction: Interaction,
    ) -> AppResult<Session> {
        if let Some((server, owner, id, result)) = &self.current {
            if server == url && owner == user && id == device && (result.is_ok() || interaction == Interaction::Silent)
            {
                return result.clone();
            }
        }
        self.reset();
        let result = Session::load(store, url, interaction);
        if matches!(&result, Err(error) if error.code == "keyring_locked") || interaction == Interaction::UserInitiated
        {
            let remembered = match &result {
                Ok(session) => Ok(session.clone()),
                Err(error) if error.code == "keyring" => Err(AppError::new(
                    "keyring_locked",
                    "Для синхронизации разрешите доступ в разделе «Облако».",
                )),
                Err(error) => Err(error.clone()),
            };
            self.current = Some((url.into(), user.into(), device.into(), remembered));
        }
        result
    }
}

impl Session {
    fn load(store: &dyn CredentialStore, server_url: &str, interaction: Interaction) -> AppResult<Self> {
        let missing = || AppError::new("sync_not_logged_in", "Нет входа в аккаунт");
        let device_token = Zeroizing::new(
            store
                .get(&key("device_token", server_url), interaction)?
                .ok_or_else(missing)?,
        );
        let encoded = Zeroizing::new(
            store
                .get(&key("export_key", server_url), interaction)?
                .ok_or_else(missing)?,
        );
        let export_key = STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| AppError::invalid("Повреждён ключ синхронизации"))?;
        Ok(Self {
            server_url: server_url.to_string(),
            device_token: (*device_token).clone(),
            export_key,
            // Публичный ключ нужен только для сверки при входе.
            server_public_key: None,
        })
    }

    pub fn save(&self, store: &dyn CredentialStore) -> AppResult<()> {
        store.set(&key("device_token", &self.server_url), &self.device_token)?;
        store.set(&key("export_key", &self.server_url), &STANDARD.encode(&self.export_key))?;
        match &self.server_public_key {
            Some(public_key) => store.set(
                &key("server_public_key", &self.server_url),
                &STANDARD.encode(public_key),
            )?,
            None => store.delete(&key("server_public_key", &self.server_url)),
        }
        Ok(())
    }

    pub fn clear(store: &dyn CredentialStore, server_url: &str) {
        for name in ["device_token", "export_key", "server_public_key"] {
            store.delete(&key(name, server_url));
        }
    }

    /// Ключ шифрования названий баз и устройств.
    pub fn metadata_key(&self) -> [u8; 32] {
        meta::metadata_key(&self.export_key)
    }

    /// Сверяет публичный ключ сервера с запомненным: защита от подмены сервера.
    pub fn check_server_key(store: &dyn CredentialStore, url: &str, current: &[u8]) -> AppResult<()> {
        let known = store
            .get(&key("server_public_key", url), Interaction::UserInitiated)?
            .map(|encoded| STANDARD.decode(encoded))
            .transpose()
            .map_err(|_| AppError::invalid("Повреждён сохранённый ключ сервера"))?;
        match known {
            Some(known) if known.as_slice() != current => Err(AppError::new(
                "sync_server_mismatch",
                "Публичный ключ сервера изменился. Это может быть подмена сервера — вход отменён.",
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::credentials::MemoryStore;

    #[test]
    fn login_checks_saved_server_key_even_when_token_is_missing() {
        let store = MemoryStore::default();
        let server = "https://example.invalid";
        let pin = key("server_public_key", server);
        store.set(&pin, &STANDARD.encode(b"known")).unwrap();
        Session::check_server_key(&store, server, b"known").unwrap();
        assert_eq!(
            Session::check_server_key(&store, server, b"other").unwrap_err().code,
            "sync_server_mismatch"
        );
        store.set(&pin, "???").unwrap();
        assert!(Session::check_server_key(&store, server, b"other").is_err());
    }
}
