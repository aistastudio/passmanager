//! Сессия аккаунта на устройстве: токен устройства, `export_key` и публичный ключ сервера.
//!
//! Всё это хранится в системном хранилище ключей и привязано к адресу сервера.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use passmanager_sync_protocol::meta;

use crate::error::{AppError, AppResult};
use crate::sync::credentials::CredentialStore;

#[derive(Debug, Clone)]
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

impl Session {
    pub fn load(store: &dyn CredentialStore, server_url: &str) -> Option<Self> {
        let device_token = store.get(&key("device_token", server_url))?;
        let export_key = STANDARD.decode(store.get(&key("export_key", server_url))?).ok()?;
        let server_public_key = store
            .get(&key("server_public_key", server_url))
            .and_then(|value| STANDARD.decode(value).ok());

        Some(Self {
            server_url: server_url.to_string(),
            device_token,
            export_key,
            server_public_key,
        })
    }

    pub fn save(&self, store: &dyn CredentialStore) -> AppResult<()> {
        store.set(&key("device_token", &self.server_url), &self.device_token)?;
        store.set(&key("export_key", &self.server_url), &STANDARD.encode(&self.export_key))?;
        match &self.server_public_key {
            Some(public_key) => store.set(&key("server_public_key", &self.server_url), &STANDARD.encode(public_key))?,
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
    pub fn check_server_key(&self, current: &[u8]) -> AppResult<()> {
        match &self.server_public_key {
            Some(known) if known.as_slice() != current => Err(AppError::new(
                "sync_server_mismatch",
                "Публичный ключ сервера изменился. Это может быть подмена сервера — вход отменён.",
            )),
            _ => Ok(()),
        }
    }
}
