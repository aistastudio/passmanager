//! Публичный сайт и отдельная сессия кабинета без доступа к файлам.
use axum::{
    Extension, Json, Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use passmanager_sync_protocol::{meta, opaque, tokens};
use serde::{Deserialize, Serialize};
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
        .route("/account/api/security/start", post(security_start))
        .route("/account/api/security/finish", post(security_finish))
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

fn unauthorized() -> ApiError {
    ApiError::Unauthorized("Войдите в личный кабинет".into())
}

async fn web_user(
    state: &AppState,
    settings: &Settings,
    headers: &HeaderMap,
) -> ApiResult<(db::User, [u8; 32], DateTime<Utc>)> {
    check_enabled(settings)?;
    let hash = session_hash(headers).ok_or_else(unauthorized)?;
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
        clear_session(state, headers).await?;
        return Err(unauthorized());
    }
    Ok((user, hash, expires_at))
}

async fn overview(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let settings = Settings::load(&state.pool).await?;
    let (user, _, expires_at) = web_user(&state, &settings, &headers).await?;
    let id = user.id;
    let email =
        meta::decrypt_name(&state.secrets.email_key, b"email", &user.email_encrypted).map_err(ApiError::internal)?;
    let quotas = quotas_for(&state, &settings, &user.plan_id).await?;
    let devices: Vec<_> = db::list_devices(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .filter(|d| d.revoked_at.is_none())
        .map(|d| json!({"id":d.id, "name":d.name_encrypted, "platform":d.platform, "seen":d.last_seen_at}))
        .collect();
    let vaults: Vec<_> = db::list_vaults(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .map(|v| json!({"name":v.name, "size":v.size, "updated":v.updated_at,"revision":v.current_revision}))
        .collect();
    // В кабинет попадают только события входа этого пользователя. Не выдаём
    // детали аудита, идентификаторы устройств и записи других действий.
    let logins = sqlx::query_as::<_, (String, DateTime<Utc>)>(
        "SELECT action, created_at FROM audit_log
         WHERE user_id = $1 AND action IN ('auth.login', 'web.login')
         ORDER BY created_at DESC, id DESC LIMIT 10",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?
    .into_iter()
    .map(|(action, date)| json!({"type": if action == "auth.login" { "app" } else { "web" }, "date": date}))
    .collect::<Vec<_>>();
    Ok(Json(json!({
        "email":email, "devices":devices, "vaults":vaults, "logins":logins,
        "maxDevices":quotas.max_devices, "maxVaults":quotas.max_vaults,
        "expiresIn":(expires_at - Utc::now()).num_seconds().clamp(0, i64::from(TTL))
    })))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum SecurityAction {
    RevokeDevice { id: Uuid },
    RevokeDevices,
    LogoutAll,
}

#[derive(Deserialize)]
struct SecurityStart {
    action: SecurityAction,
    request: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecurityFinish {
    challenge_id: Uuid,
    finalization: String,
}

// Подтверждение относится к одной операции и конкретной действующей веб-сессии.
// Нельзя использовать заранее созданную сессию обычного входа для этой операции.
async fn security_start(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    headers: HeaderMap,
    Json(body): Json<SecurityStart>,
) -> ApiResult<Json<Value>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;
    let (user, hash, expires_at) = web_user(&state, &settings, &headers).await?;
    let email =
        meta::decrypt_name(&state.secrets.email_key, b"email", &user.email_encrypted).map_err(ApiError::internal)?;
    let request = STANDARD
        .decode(&body.request)
        .map_err(|_| ApiError::BadRequest("Некорректный запрос подтверждения".into()))?;
    let started = opaque::login_start(&state.setup, Some(&user.opaque_registration), &request, &email)
        .map_err(|_| ApiError::BadRequest("Некорректные данные подтверждения".into()))?;
    let challenge = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO web_security_challenges (id, session_hash, action, state, expires_at)
                 VALUES ($1, $2, $3, $4, LEAST($5, now() + interval '120 seconds'))",
    )
    .bind(challenge)
    .bind(hash.as_slice())
    .bind(serde_json::to_value(body.action).map_err(ApiError::internal)?)
    .bind(started.state)
    .bind(expires_at)
    .execute(&state.pool)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(
        json!({"challengeId":challenge, "response":STANDARD.encode(started.response)}),
    ))
}

async fn security_finish(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    headers: HeaderMap,
    Json(body): Json<SecurityFinish>,
) -> ApiResult<Response> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;
    let (user, hash, _) = web_user(&state, &settings, &headers).await?;
    // Удаляем вызов до проверки ответа. Повторить его нельзя даже при ошибке.
    let (action, challenge): (Value, Vec<u8>) = sqlx::query_as(
        "DELETE FROM web_security_challenges
         WHERE id = $1 AND session_hash = $2 AND expires_at > now() RETURNING action, state",
    )
    .bind(body.challenge_id)
    .bind(hash.as_slice())
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::internal)?
    .ok_or_else(|| ApiError::BadRequest("Подтверждение истекло. Повторите операцию".into()))?;
    let finalization = STANDARD
        .decode(&body.finalization)
        .map_err(|_| ApiError::BadRequest("Некорректные данные подтверждения".into()))?;
    let email =
        meta::decrypt_name(&state.secrets.email_key, b"email", &user.email_encrypted).map_err(ApiError::internal)?;
    if opaque::login_finish(&challenge, &finalization, &email).is_err() {
        let _ = db::audit(&state.pool, Some(user.id), None, "web.security_failed", json!({})).await;
        return Err(ApiError::Unauthorized("Неверный пароль".into()));
    }

    // Сериализуем операции пользователя и повторно проверяем сессию перед записью.
    // В частности, параллельный выход из кабинета аннулирует подтверждение.
    let action: SecurityAction = serde_json::from_value(action).map_err(ApiError::internal)?;
    let mut tx = state.pool.begin().await.map_err(ApiError::internal)?;
    let locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE id = $1 AND status = 'active' AND (NOT $2 OR email_verified) FOR UPDATE",
    )
    .bind(user.id)
    .bind(settings.email_verification)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if locked.is_none() {
        return Err(unauthorized());
    }
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM web_sessions WHERE token_hash = $1 AND user_id = $2 AND expires_at > now() FOR UPDATE",
    )
    .bind(hash.as_slice())
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if active.is_none() {
        return Err(unauthorized());
    }
    let (event, details, logout): (&str, Value, bool) = match action {
        SecurityAction::RevokeDevice { id } => {
            let result = sqlx::query(
                "UPDATE devices SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
            )
            .bind(id)
            .bind(user.id)
            .execute(&mut *tx)
            .await
            .map_err(ApiError::internal)?;
            if result.rows_affected() == 0 {
                return Err(ApiError::NotFound("Устройство не найдено или уже отозвано".into()));
            }
            ("web.device_revoke", json!({"device":id}), false)
        }
        SecurityAction::RevokeDevices => {
            let result = sqlx::query("UPDATE devices SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL")
                .bind(user.id)
                .execute(&mut *tx)
                .await
                .map_err(ApiError::internal)?;
            ("web.devices_revoke", json!({"count":result.rows_affected()}), false)
        }
        SecurityAction::LogoutAll => {
            let result = sqlx::query("DELETE FROM web_sessions WHERE user_id = $1")
                .bind(user.id)
                .execute(&mut *tx)
                .await
                .map_err(ApiError::internal)?;
            ("web.logout_all", json!({"count":result.rows_affected()}), true)
        }
    };
    sqlx::query("INSERT INTO audit_log (user_id, action, details) VALUES ($1, $2, $3)")
        .bind(user.id)
        .bind(event)
        .bind(details)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    tx.commit().await.map_err(ApiError::internal)?;
    if logout {
        Ok(([(header::SET_COOKIE, cookie("", 0))], StatusCode::NO_CONTENT).into_response())
    } else {
        Ok(StatusCode::NO_CONTENT.into_response())
    }
}
