//! Публичный сайт и отдельная сессия просмотра сведений об аккаунте.
use axum::{
    Extension, Json, Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use passmanager_sync_protocol::{meta, tokens};
use serde_json::{Value, json};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use crate::api_auth::{LoginFinish, authenticate, create_account, quotas_for, rate_limit, record_login};
use crate::auth::ClientIp;
use crate::error::{ApiError, ApiResult};
use crate::settings::Settings;
use crate::{AppState, db};

const TTL: i32 = 900;
const COOKIE: &str = "pm_web";

pub fn router(state: &AppState) -> Router<AppState> {
    let dir = &state.config.web_static_dir;
    let api = Router::new()
        .route("/account/api/register", post(register))
        .route("/account/api/login", post(login))
        .route("/account/api/overview", get(overview))
        .route("/account/api/logout", post(logout))
        .route_layer(middleware::from_fn(same_origin));
    Router::new()
        .route_service("/", ServeFile::new(dir.join("index.html")))
        .route("/account", get(|| async { Redirect::permanent("/account/") }))
        .route_service("/account/", ServeFile::new(dir.join("account/index.html")))
        .nest_service("/assets", ServeDir::new(dir.join("assets")))
        .merge(api)
        .layer(middleware::from_fn(headers))
}

async fn headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ));
    response
}

// Заголовок нельзя отправить межсайтовой формой. CORS для кабинета не включён.
async fn same_origin(request: Request, next: Next) -> Response {
    let h = request.headers();
    if h.get("x-passmanager-web").is_none_or(|v| v != "1")
        || h.get("sec-fetch-site").is_some_and(|v| v != "same-origin")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

fn session_hash(h: &HeaderMap) -> Option<[u8; 32]> {
    h.get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, token)| tokens::hash_token(token))
}

fn cookie(token: &str, ttl: i32) -> HeaderValue {
    // Браузеры разрешают Secure для localhost при локальной разработке.
    format!("{COOKIE}={token}; Path=/account/api; HttpOnly; SameSite=Strict; Secure; Max-Age={ttl}")
        .parse()
        .expect("base64url cookie")
}

fn check_enabled(settings: &Settings) -> ApiResult<()> {
    if !settings.features.web_ui {
        return Err(ApiError::Forbidden("Личный кабинет отключён администратором".into()));
    }
    if settings.maintenance {
        return Err(ApiError::Forbidden("Сервер на обслуживании".into()));
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct WebRegistration {
    email: String,
    upload: String,
}

async fn register(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<WebRegistration>,
) -> ApiResult<Json<Value>> {
    let settings = Settings::load(&state.pool).await?;
    check_enabled(&settings)?;
    rate_limit(&state, &settings, client)?;
    create_account(&state, &settings, &body.email, &body.upload).await?;
    // Сессию выдаём только после отдельного входа с доказательством знания пароля.
    Ok(Json(json!({"verificationRequired": settings.email_verification})))
}

async fn login(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    headers: HeaderMap,
    Json(body): Json<LoginFinish>,
) -> ApiResult<Response> {
    let settings = Settings::load(&state.pool).await?;
    check_enabled(&settings)?;
    rate_limit(&state, &settings, client)?;
    let user = authenticate(&state, &body).await?;
    if settings.email_verification && !user.email_verified {
        return Err(ApiError::VerificationRequired);
    }
    record_login(&state, user.id, "web.login").await?;
    let token = tokens::generate_token();
    clear_session(&state, &headers).await?;
    sqlx::query(
        "INSERT INTO web_sessions (token_hash, user_id, expires_at)
         VALUES ($1, $2, now() + $3::int * interval '1 second')",
    )
    .bind(tokens::hash_token(&token).as_slice())
    .bind(user.id)
    .bind(TTL)
    .execute(&state.pool)
    .await
    .map_err(ApiError::internal)?;
    Ok(([(header::SET_COOKIE, cookie(&token, TTL))], StatusCode::NO_CONTENT).into_response())
}

async fn clear_session(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    if let Some(hash) = session_hash(headers) {
        sqlx::query("DELETE FROM web_sessions WHERE token_hash = $1")
            .bind(hash.as_slice())
            .execute(&state.pool)
            .await
            .map_err(ApiError::internal)?;
    }
    Ok(())
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    clear_session(&state, &headers).await?;
    Ok(([(header::SET_COOKIE, cookie("", 0))], StatusCode::NO_CONTENT).into_response())
}

async fn overview(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let unauthorized = || ApiError::Unauthorized("Войдите в личный кабинет".into());
    let settings = Settings::load(&state.pool).await?;
    check_enabled(&settings)?;
    let hash = session_hash(&headers).ok_or_else(unauthorized)?;
    let (id, expires_at): (Uuid, DateTime<Utc>) =
        sqlx::query_as("SELECT user_id, expires_at FROM web_sessions WHERE token_hash = $1 AND expires_at > now()")
            .bind(hash.as_slice())
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::internal)?
            .ok_or_else(unauthorized)?;
    let user = db::user_by_id(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(unauthorized)?;
    if user.status != "active" || (settings.email_verification && !user.email_verified) {
        clear_session(&state, &headers).await?;
        return Err(unauthorized());
    }
    let email =
        meta::decrypt_name(&state.secrets.email_key, b"email", &user.email_encrypted).map_err(ApiError::internal)?;
    let quotas = quotas_for(&state, &settings, &user.plan_id).await?;
    let devices: Vec<_> = db::list_devices(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .filter(|d| d.revoked_at.is_none())
        .map(|d| json!({"name":d.name_encrypted, "platform":d.platform, "seen":d.last_seen_at}))
        .collect();
    let vaults: Vec<_> = db::list_vaults(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .map(|v| json!({"name":v.name, "size":v.size, "updated":v.updated_at,"revision":v.current_revision}))
        .collect();
    Ok(Json(json!({
        "email":email, "devices":devices, "vaults":vaults,
        "maxDevices":quotas.max_devices, "maxVaults":quotas.max_vaults,
        "expiresIn":(expires_at - Utc::now()).num_seconds().clamp(0, i64::from(TTL))
    })))
}
