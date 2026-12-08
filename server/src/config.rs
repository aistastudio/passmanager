//! Конфигурация сервера из переменных окружения.

use std::net::SocketAddr;
use std::path::PathBuf;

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
    pub database_url: String,
    /// Общий токен этапа 0: один на весь сервер, заменяет аккаунты.
    pub shared_token: String,
    pub max_blob_bytes: usize,
    pub blobs: BlobBackend,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let bind = var("BIND")
            .unwrap_or_else(|| "127.0.0.1:8787".to_string())
            .parse::<SocketAddr>()
            .context("BIND должен быть адресом вида 127.0.0.1:8787")?;

        let database_url = var("DATABASE_URL").context("Не задана переменная DATABASE_URL")?;

        let shared_token = var("SHARED_TOKEN").context("Не задана переменная SHARED_TOKEN")?;
        if shared_token.len() < 16 {
            bail!("SHARED_TOKEN должен быть не короче 16 символов");
        }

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
            database_url,
            shared_token,
            max_blob_bytes,
            blobs,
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
