//! Конфигурация сервера из переменных окружения.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::storage::BlobStore;

#[derive(Debug, Clone)]
pub enum BlobBackend {
    /// Локальная папка: для тестов и минимального self-host без MinIO.
    Fs { root: PathBuf },
    /// S3-совместимое хранилище (MinIO, AWS S3).
    S3 {
        endpoint: String,
        bucket: String,
        access_key: String,
        secret_key: String,
        region: String,
        prefix: String,
    },
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    /// Отдельный адрес админ-панели. Если не задан, панель доступна на основном
    /// адресе по пути `/admin` — так удобно при самостоятельном развёртывании.
    pub admin_bind: Option<SocketAddr>,
    pub database_url: String,
    pub max_blob_bytes: usize,
    pub blobs: BlobBackend,
    /// Время жизни токена доступа; токен устройства живёт до отзыва.
    pub access_token_ttl: Duration,
    pub admin_session_ttl: Duration,
    /// Идентификатор и адрес, на которых браузер регистрирует passkey администратора.
    pub admin_rp_id: String,
    pub admin_rp_origin: String,
    /// Папка со статическими файлами админ-панели.
    pub admin_static_dir: PathBuf,
    /// Публичный сайт и клиент веб-кабинета.
    pub web_static_dir: PathBuf,
    /// Публичный адрес сервера: попадает в письма.
    pub public_url: Option<String>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn seconds(name: &str, default: u64) -> Result<Duration> {
    let value = var(name)
        .map(|v| v.parse::<u64>())
        .transpose()
        .with_context(|| format!("{name} должен быть целым числом секунд"))?
        .unwrap_or(default);
    Ok(Duration::from_secs(value))
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let bind = var("BIND")
            .unwrap_or_else(|| "127.0.0.1:8787".to_string())
            .parse::<SocketAddr>()
            .context("BIND должен быть адресом вида 127.0.0.1:8787")?;

        let admin_bind = var("ADMIN_BIND")
            .map(|value| value.parse::<SocketAddr>())
            .transpose()
            .context("ADMIN_BIND должен быть адресом вида 127.0.0.1:8788")?;

        let database_url = var("DATABASE_URL").context("Не задана переменная DATABASE_URL")?;

        let max_blob_bytes = var("MAX_BLOB_BYTES")
            .map(|v| v.parse::<usize>())
            .transpose()
            .context("MAX_BLOB_BYTES должен быть целым числом")?
            .unwrap_or(64 * 1024 * 1024);

        let blobs = match var("BLOB_BACKEND").as_deref().unwrap_or("fs") {
            "fs" => BlobBackend::Fs {
                root: PathBuf::from(var("BLOB_FS_ROOT").unwrap_or_else(|| "./data/blobs".to_string())),
            },
            "s3" => BlobBackend::S3 {
                endpoint: var("S3_ENDPOINT").context("Для BLOB_BACKEND=s3 нужен S3_ENDPOINT")?,
                bucket: var("S3_BUCKET").context("Для BLOB_BACKEND=s3 нужен S3_BUCKET")?,
                access_key: var("S3_ACCESS_KEY").context("Для BLOB_BACKEND=s3 нужен S3_ACCESS_KEY")?,
                secret_key: var("S3_SECRET_KEY").context("Для BLOB_BACKEND=s3 нужен S3_SECRET_KEY")?,
                region: var("S3_REGION").unwrap_or_else(|| "us-east-1".to_string()),
                prefix: var("S3_PREFIX").unwrap_or_default(),
            },
            other => bail!("Неизвестный BLOB_BACKEND: {other} (доступны fs и s3)"),
        };

        Ok(Self {
            bind,
            admin_bind,
            database_url,
            max_blob_bytes,
            blobs,
            access_token_ttl: seconds("ACCESS_TOKEN_TTL_SECS", 15 * 60)?,
            admin_session_ttl: seconds("ADMIN_SESSION_TTL_SECS", 30 * 60)?,
            admin_rp_id: var("ADMIN_RP_ID").unwrap_or_else(|| "localhost".to_string()),
            admin_rp_origin: var("ADMIN_RP_ORIGIN").unwrap_or_else(|| "http://localhost:8787".to_string()),
            admin_static_dir: PathBuf::from(var("ADMIN_STATIC_DIR").unwrap_or_else(|| "./admin/dist".to_string())),
            web_static_dir: PathBuf::from(var("WEB_STATIC_DIR").unwrap_or_else(|| "./web/dist".to_string())),
            public_url: var("PUBLIC_URL"),
        })
    }

    pub fn blob_store(&self) -> Result<BlobStore> {
        match &self.blobs {
            BlobBackend::Fs { root } => Ok(BlobStore::fs(root.clone())),
            BlobBackend::S3 {
                endpoint,
                bucket,
                access_key,
                secret_key,
                region,
                prefix,
            } => BlobStore::s3(endpoint, bucket, access_key, secret_key, region, prefix),
        }
    }
}
