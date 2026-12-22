//! Сервер облачной синхронизации Passmanager.
//!
//! Хранит зашифрованные файлы KDBX и метаданные ревизий, не имея доступа к
//! содержимому баз. Аккаунты — OPAQUE (пароль не покидает клиент), доступ
//! выдаётся устройствам, админ-панель входит по passkey.

pub mod admin;
pub mod api;
pub mod api_auth;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod mail;
pub mod ratelimit;
pub mod secrets;
pub mod settings;
pub mod storage;
mod web;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use opaque_ke::ServerSetup;
use passmanager_sync_protocol::opaque;
use sqlx::PgPool;

use crate::admin::AdminState;
use crate::auth::ClientIp;
use crate::config::Config;
use crate::mail::Mailer;
use crate::ratelimit::Limiter;
use crate::secrets::Secrets;
use crate::storage::BlobStore;

/// Состояние приложения, общее для всех обработчиков.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub blobs: Arc<BlobStore>,
    pub config: Arc<Config>,
    pub secrets: Arc<Secrets>,
    /// Ключевой материал OPAQUE.
    pub setup: Arc<ServerSetup<opaque::Suite>>,
    pub limiter: Arc<Limiter>,
    pub mailer: Arc<Mailer>,
    pub admin: Arc<AdminState>,
}

impl AppState {
    /// Создаёт состояние: загружает (или создаёт при первом запуске) секреты сервера.
    pub async fn new(pool: PgPool, blobs: BlobStore, config: Config) -> anyhow::Result<Self> {
        let secrets = Secrets::load(&pool)
            .await
            .map_err(|e| anyhow::anyhow!("не удалось загрузить секреты сервера: {e:?}"))?;
        let setup = opaque::load_server_setup(&secrets.opaque_setup)
            .map_err(|e| anyhow::anyhow!("ключевой материал OPAQUE повреждён: {e}"))?;
        let admin = AdminState::new(&config)?;
        let mailer = Mailer::Disabled;

        Ok(Self {
            pool,
            blobs: Arc::new(blobs),
            config: Arc::new(config),
            secrets: Arc::new(secrets),
            setup: Arc::new(setup),
            limiter: Arc::new(Limiter::default()),
            mailer: Arc::new(mailer),
            admin: Arc::new(admin),
        })
    }
}

/// Запоминает адрес клиента для ограничения частоты запросов.
async fn insert_client_ip(mut request: Request, next: Next) -> Response {
    if let Some(ConnectInfo(address)) = request.extensions().get::<ConnectInfo<SocketAddr>>().copied() {
        request.extensions_mut().insert(ClientIp(address.ip()));
    }
    next.run(request).await
}

/// Маршруты API и админ-панели (панель — по пути `/admin`).
pub fn router(state: AppState) -> Router {
    let protected = api::protected_router(&state)
        .merge(api_auth::protected_router())
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_auth));
    let api = Router::new()
        .merge(web::router(&state))
        .merge(api::public_router())
        .merge(api_auth::public_router())
        .merge(protected)
        .layer(middleware::from_fn(insert_client_ip))
        .with_state(state.clone());
    if state.config.admin_bind.is_some() {
        api
    } else {
        api.nest_service("/admin", admin::router(&state).with_state(state))
    }
}

/// Запускает сервер на уже привязанном слушателе. Используется и бинарником,
/// и интеграционными тестами клиента.
pub async fn serve(state: AppState, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Запускает только админ-панель на отдельном адресе: панель доступна по `/admin`,
/// корень перенаправляет на неё.
pub async fn serve_admin(state: AppState, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
    let admin = admin::router(&state).with_state(state);
    let app = Router::new()
        .nest_service("/admin", admin)
        .fallback(|| async { axum::response::Redirect::temporary("/admin/") });
    axum::serve(listener, app.into_make_service()).await?;
    Ok(())
}
