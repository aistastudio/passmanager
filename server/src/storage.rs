//! Хранилище блобов: локальная папка или S3-совместимое хранилище.
//!
//! Ключи объектов формирует только сервер. Объекты неизменяемы: новая ревизия
//! всегда получает новый ключ, перезаписи не бывает.

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStoreExt, PutPayload};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Объект не найден: {0}")]
    NotFound(String),
    #[error("Ошибка хранилища: {0}")]
    Other(String),
}

pub enum BlobStore {
    Fs { root: PathBuf },
    S3 { store: Arc<object_store::aws::AmazonS3>, prefix: String },
}

fn check_key(key: &str) -> Result<()> {
    let ok = !key.is_empty()
        && !key.starts_with('/')
        && key
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    if !ok {
        bail!("Недопустимый ключ объекта: {key}");
    }
    Ok(())
}

impl BlobStore {
    pub fn fs(root: impl Into<PathBuf>) -> Self {
        Self::Fs { root: root.into() }
    }

    pub fn s3(
        endpoint: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
        region: &str,
        prefix: &str,
    ) -> Result<Self> {
        let store = AmazonS3Builder::new()
            .with_endpoint(endpoint)
            .with_bucket_name(bucket)
            .with_access_key_id(access_key)
            .with_secret_access_key(secret_key)
            .with_region(region)
            // MinIO в локальной разработке работает по http://.
            .with_allow_http(endpoint.starts_with("http://"))
            .build()
            .context("Не удалось настроить S3-хранилище")?;
        Ok(Self::S3 {
            store: Arc::new(store),
            prefix: prefix.trim_matches('/').to_string(),
        })
    }

    fn s3_path(&self, key: &str) -> ObjectPath {
        match self {
            Self::S3 { prefix, .. } if !prefix.is_empty() => ObjectPath::from(format!("{prefix}/{key}")),
            _ => ObjectPath::from(key),
        }
    }

    pub async fn put(&self, key: &str, data: Bytes) -> Result<(), StorageError> {
        check_key(key).map_err(|e| StorageError::Other(e.to_string()))?;
        match self {
            Self::Fs { root } => write_file(&root.join(key), &data).map_err(|e| StorageError::Other(e.to_string())),
            Self::S3 { store, .. } => store
                .put(&self.s3_path(key), PutPayload::from_bytes(data))
                .await
                .map(|_| ())
                .map_err(|e| StorageError::Other(e.to_string())),
        }
    }

    pub async fn get(&self, key: &str) -> Result<Bytes, StorageError> {
        check_key(key).map_err(|e| StorageError::Other(e.to_string()))?;
        match self {
            Self::Fs { root } => std::fs::read(root.join(key))
                .map(Bytes::from)
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => StorageError::NotFound(key.to_string()),
                    _ => StorageError::Other(e.to_string()),
                }),
            Self::S3 { store, .. } => {
                let result = store.get(&self.s3_path(key)).await.map_err(map_s3_error(key))?;
                result.bytes().await.map_err(map_s3_error(key))
            }
        }
    }

    pub async fn delete(&self, key: &str) -> Result<(), StorageError> {
        check_key(key).map_err(|e| StorageError::Other(e.to_string()))?;
        match self {
            Self::Fs { root } => match std::fs::remove_file(root.join(key)) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StorageError::Other(e.to_string())),
            },
            Self::S3 { store, .. } => match store.delete(&self.s3_path(key)).await {
                Ok(()) => Ok(()),
                Err(object_store::Error::NotFound { .. }) => Ok(()),
                Err(e) => Err(StorageError::Other(e.to_string())),
            },
        }
    }
}

fn map_s3_error(key: &str) -> impl Fn(object_store::Error) -> StorageError + '_ {
    move |error| match error {
        object_store::Error::NotFound { .. } => StorageError::NotFound(key.to_string()),
        other => StorageError::Other(other.to_string()),
    }
}

/// Запись через временный файл и переименование: объект появляется целиком или никак.
fn write_file(path: &FsPath, data: &[u8]) -> Result<()> {
    use std::io::Write;

    let dir = path.parent().context("У ключа нет родительской папки")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    Ok(())
}
