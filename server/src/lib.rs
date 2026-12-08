//! Сервер облачной синхронизации Passmanager.
//!
//! Этап 0 — прототип протокола: хранилище блобов, метаданные в Postgres,
//! один общий токен вместо аккаунтов. Содержимое баз сервер не расшифровывает
//! и не видит: он хранит готовые зашифрованные файлы KDBX.

pub mod api;
pub mod config;
pub mod db;
pub mod error;
pub mod storage;

use std::sync::Arc;

use sqlx::PgPool;

use crate::config::Config;
use crate::storage::BlobStore;

/// Состояние приложения, общее для всех обработчиков.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub blobs: Arc<BlobStore>,
    pub config: Arc<Config>,
}

impl AppState {
    pub fn new(pool: PgPool, blobs: BlobStore, config: Config) -> Self {
        Self {
            pool,
            blobs: Arc::new(blobs),
            config: Arc::new(config),
        }
    }
}

/// Запускает сервер на уже привязанном слушателе. Используется и бинарником,
/// и интеграционными тестами клиента.
pub async fn serve(state: AppState, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
    axum::serve(listener, api::router(state)).await?;
    Ok(())
}
