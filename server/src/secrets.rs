//! Секреты сервера: ключевой материал OPAQUE, секрет хеша почты и ключ шифрования почты.
//!
//! Берутся из переменных окружения, а если их нет — создаются один раз
//! и хранятся в таблице `server_secrets`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sqlx::{PgPool, Row};

use crate::error::{ApiError, ApiResult};

const OPAQUE_SETUP: &str = "opaque_setup";
const EMAIL_PEPPER: &str = "email_pepper";
const EMAIL_KEY: &str = "email_key";

#[derive(Clone)]
pub struct Secrets {
    /// Сериализованный `ServerSetup` OPAQUE.
    pub opaque_setup: Vec<u8>,
    /// Секрет HMAC для хеша почты.
    pub email_pepper: [u8; 32],
    /// Ключ шифрования почты на сервере.
    pub email_key: [u8; 32],
}

impl Secrets {
    pub async fn load(pool: &PgPool) -> ApiResult<Self> {
        let opaque_setup = match env_secret("OPAQUE_SETUP")? {
            Some(bytes) => bytes,
            None => load_or_create(pool, OPAQUE_SETUP, passmanager_sync_protocol::opaque::generate_server_setup).await?,
        };
        let email_pepper = fixed(load_or_create(pool, EMAIL_PEPPER, random_bytes).await?, "email_pepper")?;
        let email_key = fixed(load_or_create(pool, EMAIL_KEY, random_bytes).await?, "email_key")?;

        Ok(Self {
            opaque_setup,
            email_pepper,
            email_key,
        })
    }
}

fn random_bytes() -> Vec<u8> {
    rand::random::<[u8; 32]>().to_vec()
}

fn fixed(bytes: Vec<u8>, name: &str) -> ApiResult<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| ApiError::internal(format!("секрет {name} должен быть длиной 32 байта")))
}

fn env_secret(name: &str) -> ApiResult<Option<Vec<u8>>> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => STANDARD
            .decode(value.trim())
            .map(Some)
            .map_err(|_| ApiError::internal(format!("{name} должен быть в формате Base64"))),
        _ => Ok(None),
    }
}

/// Читает секрет из базы или создаёт его при первом запуске.
/// `INSERT ... ON CONFLICT DO NOTHING` делает операцию безопасной при параллельном старте.
async fn load_or_create(pool: &PgPool, key: &str, generate: fn() -> Vec<u8>) -> ApiResult<Vec<u8>> {
    sqlx::query("INSERT INTO server_secrets (key, value) VALUES ($1, $2) ON CONFLICT (key) DO NOTHING")
        .bind(key)
        .bind(generate())
        .execute(pool)
        .await
        .map_err(ApiError::internal)?;

    let row = sqlx::query("SELECT value FROM server_secrets WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .map_err(ApiError::internal)?;
    Ok(row.get("value"))
}
