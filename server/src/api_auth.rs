//! Аккаунт: регистрация и вход OPAQUE, подтверждение почты, устройства.

use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use passmanager_sync_protocol::{email, meta, opaque, tokens};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{Auth, ClientIp, bearer, issue_device};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::mail::Mailer;
use crate::settings::{RegistrationMode, Settings};

const MAX_DEVICE_NAME: usize = 1024;
const LOGIN_SESSION_TTL: std::time::Duration = std::time::Duration::from_secs(120);
const EMAIL_CODE_TTL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

pub fn public_router() -> Router<AppState> {
    Router::new()
        .route("/v1/auth/register/start", post(register_start))
        .route("/v1/auth/register/finish", post(register_finish))
        .route("/v1/auth/login/start", post(login_start))
        .route("/v1/auth/login/finish", post(login_finish))
        .route("/v1/auth/refresh", post(refresh))
        .route("/v1/auth/verify", post(verify_email))
        .route("/v1/auth/verify/resend", post(resend_code))
}

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route("/v1/devices", get(list_devices).delete(revoke_others))
        .route("/v1/devices/{id}", patch(rename_device).delete(revoke_device))
        .route("/v1/account", get(account).delete(delete_account))
}

// --- DTO ---

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterStart {
    email: String,
    request: String,
}

#[derive(Debug, Serialize)]
struct RegisterStartResponse {
    response: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterFinish {
    email: String,
    upload: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    platform: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginStart {
    email: String,
    request: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginStartResponse {
    session_id: Uuid,
    response: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoginFinish {
    session_id: Uuid,
    finalization: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    platform: String,
}

#[derive(Debug, Deserialize)]
struct EmailCode {
    email: String,
    #[serde(default)]
    code: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthTokens {
    /// `authenticated` или `verification_required`.
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_token: Option<String>,
    access_expires_in: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RefreshResponse {
    access_token: String,
    device_id: Uuid,
    access_expires_in: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceDto {
    id: Uuid,
    /// Название, зашифрованное клиентом.
    name: String,
    platform: String,
    created_at: chrono::DateTime<chrono::Utc>,
    last_seen_at: chrono::DateTime<chrono::Utc>,
    revoked: bool,
    current: bool,
}

#[derive(Debug, Deserialize)]
struct RenameDevice {
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountDto {
    user_id: Uuid,
    email_verified: bool,
    plan: String,
    quotas: crate::settings::Quotas,
    vaults: i64,
    devices: i64,
    bytes: i64,
}

// --- Вспомогательное ---

fn decode(value: &str) -> ApiResult<Vec<u8>> {
    STANDARD
        .decode(value)
        .map_err(|_| ApiError::BadRequest("Ожидались данные в формате Base64".into()))
}

fn encode(value: &[u8]) -> String {
    STANDARD.encode(value)
}

fn device_fields(name: &str, platform: &str) -> ApiResult<(String, String)> {
    if name.chars().count() > MAX_DEVICE_NAME || platform.chars().count() > 64 {
        return Err(ApiError::BadRequest("Слишком длинное название устройства".into()));
    }
    let platform: String = platform
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    Ok((name.to_string(), platform))
}

/// Ограничение частоты запросов к маршрутам входа по адресу клиента.
pub(crate) fn rate_limit(state: &AppState, settings: &Settings, client: Option<Extension<ClientIp>>) -> ApiResult<()> {
    let key = client
        .map(|Extension(ip)| ip.0.to_string())
        .unwrap_or_else(|| "local".to_string());
    if state
        .limiter
        .allow(&format!("auth:{key}"), settings.rate_limits.auth_per_minute)
    {
        Ok(())
    } else {
        Err(ApiError::TooManyRequests(
            "Слишком много попыток. Подождите минуту.".into(),
        ))
    }
}

pub(crate) async fn quotas_for(
    state: &AppState,
    settings: &Settings,
    plan_id: &str,
) -> ApiResult<crate::settings::Quotas> {
    // При выключенных тарифах все получают план по умолчанию.
    let effective = if settings.plans_enabled {
        plan_id
    } else {
        &settings.default_plan
    };
    db::plan_quotas(&state.pool, effective)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::internal(format!("план {effective} не найден")))
}

async fn tokens_for(
    state: &AppState,
    settings: &Settings,
    user_id: Uuid,
    plan_id: &str,
    device_name: &str,
    platform: &str,
) -> ApiResult<AuthTokens> {
    let quotas = quotas_for(state, settings, plan_id).await?;
    let issued = issue_device(state, user_id, device_name, platform, quotas).await?;
    Ok(AuthTokens {
        status: "authenticated",
        user_id: Some(user_id),
        device_id: Some(issued.device_id),
        access_token: Some(issued.access_token),
        device_token: Some(issued.device_token),
        access_expires_in: state.config.access_token_ttl.as_secs(),
    })
}

fn verification_required(state: &AppState) -> AuthTokens {
    AuthTokens {
        status: "verification_required",
        user_id: None,
        device_id: None,
        access_token: None,
        device_token: None,
        access_expires_in: state.config.access_token_ttl.as_secs(),
    }
}

async fn send_code(state: &AppState, user_id: Uuid, address: &str) -> ApiResult<()> {
    state.mailer.ensure_enabled()?;
    if !state.limiter.allow(&format!("send-code:{user_id}"), 3) {
        return Err(ApiError::TooManyRequests("Повторите отправку через минуту".into()));
    }
    let code = Mailer::generate_code();
    db::create_email_code(&state.pool, user_id, &tokens::hash_token(&code), EMAIL_CODE_TTL)
        .await
        .map_err(ApiError::internal)?;
    state.mailer.send_verification(address, &code).await
}

// --- Регистрация ---

async fn register_start(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<RegisterStart>,
) -> ApiResult<Json<RegisterStartResponse>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;

    check_registration(&settings)?;

    let address = email::normalize(&body.email).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = email::hash(&address, &state.secrets.email_pepper);
    if db::user_by_email_hash(&state.pool, &hash)
        .await
        .map_err(ApiError::internal)?
        .is_some()
    {
        return Err(ApiError::ConflictMessage("Этот адрес уже зарегистрирован".into()));
    }

    let response = opaque::registration_start(&state.setup, &decode(&body.request)?, &address)
        .map_err(|_| ApiError::BadRequest("Некорректный запрос регистрации".into()))?;
    Ok(Json(RegisterStartResponse {
        response: encode(&response),
    }))
}

async fn register_finish(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<RegisterFinish>,
) -> ApiResult<Json<AuthTokens>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;
    let (device_name, platform) = device_fields(&body.device_name, &body.platform)?;
    let user = create_account(&state, &settings, &body.email, &body.upload).await?;
    if settings.email_verification {
        return Ok(Json(verification_required(&state)));
    }
    Ok(Json(
        tokens_for(&state, &settings, user.id, &user.plan_id, &device_name, &platform).await?,
    ))
}

fn check_registration(settings: &Settings) -> ApiResult<()> {
    if settings.maintenance {
        return Err(ApiError::Forbidden("Сервер на обслуживании".into()));
    }
    if settings.registration != RegistrationMode::Open {
        return Err(ApiError::Forbidden("Регистрация закрыта".into()));
    }

    Ok(())
}

/// Общий шаг регистрации. Только настольный клиент затем запрашивает токены устройства.
pub(crate) async fn create_account(
    state: &AppState,
    settings: &Settings,
    email: &str,
    upload: &str,
) -> ApiResult<db::User> {
    check_registration(settings)?;
    let address = email::normalize(email).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = email::hash(&address, &state.secrets.email_pepper);
    if settings.email_verification {
        state.mailer.ensure_enabled()?;
    }
    let password_file = opaque::registration_finish(&decode(upload)?)
        .map_err(|_| ApiError::BadRequest("Некорректные данные регистрации".into()))?;

    // Почта нужна для писем: хранится зашифрованной ключом сервера.
    let email_encrypted = meta::encrypt_name(&state.secrets.email_key, b"email", &address);
    let user = db::create_user(
        &state.pool,
        Uuid::new_v4(),
        &hash,
        &email_encrypted,
        &password_file,
        &settings.default_plan,
    )
    .await
    .map_err(ApiError::internal)?
    .ok_or_else(|| ApiError::ConflictMessage("Этот адрес уже зарегистрирован".into()))?;

    db::audit(&state.pool, Some(user.id), None, "auth.register", serde_json::json!({}))
        .await
        .map_err(ApiError::internal)?;

    if settings.email_verification {
        send_code(state, user.id, &address).await?;
    }
    Ok(user)
}

// --- Вход ---

async fn login_start(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<LoginStart>,
) -> ApiResult<Json<LoginStartResponse>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;

    let address = email::normalize(&body.email).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = email::hash(&address, &state.secrets.email_pepper);
    let user = db::user_by_email_hash(&state.pool, &hash)
        .await
        .map_err(ApiError::internal)?;

    // Для неизвестного адреса сервер отвечает так же, как для существующего.
    let started = opaque::login_start(
        &state.setup,
        user.as_ref().map(|user| user.opaque_registration.as_slice()),
        &decode(&body.request)?,
        &address,
    )
    .map_err(|_| ApiError::BadRequest("Некорректный запрос входа".into()))?;

    let session_id = Uuid::new_v4();
    db::create_login_session(
        &state.pool,
        session_id,
        user.as_ref().map(|user| user.id),
        &started.state,
        LOGIN_SESSION_TTL,
    )
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(LoginStartResponse {
        session_id,
        response: encode(&started.response),
    }))
}

async fn login_finish(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<LoginFinish>,
) -> ApiResult<Json<AuthTokens>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;

    let user = authenticate(&state, &body).await?;
    if settings.email_verification && !user.email_verified {
        return Ok(Json(verification_required(&state)));
    }
    let (device_name, platform) = device_fields(&body.device_name, &body.platform)?;
    record_login(&state, user.id, "auth.login").await?;
    Ok(Json(
        tokens_for(&state, &settings, user.id, &user.plan_id, &device_name, &platform).await?,
    ))
}

pub(crate) async fn authenticate(state: &AppState, body: &LoginFinish) -> ApiResult<db::User> {
    let (user_id, session_state) = db::take_login_session(&state.pool, body.session_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::BadRequest("Сессия входа не найдена или истекла".into()))?;

    let invalid = || ApiError::Unauthorized("Неверная почта или пароль".into());
    let user_id = user_id.ok_or_else(invalid)?;
    let user = db::user_by_id(&state.pool, user_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(invalid)?;
    let address =
        meta::decrypt_name(&state.secrets.email_key, b"email", &user.email_encrypted).map_err(ApiError::internal)?;

    if opaque::login_finish(&session_state, &decode(&body.finalization)?, &address).is_err() {
        let _ = db::audit(
            &state.pool,
            Some(user.id),
            None,
            "auth.login_failed",
            serde_json::json!({}),
        )
        .await;
        return Err(invalid());
    }

    if user.status != "active" {
        return Err(ApiError::Forbidden("Аккаунт заблокирован".into()));
    }
    Ok(user)
}

pub(crate) async fn record_login(state: &AppState, id: Uuid, event: &str) -> ApiResult<()> {
    db::touch_login(&state.pool, id).await.map_err(ApiError::internal)?;
    db::audit(&state.pool, Some(id), None, event, serde_json::json!({}))
        .await
        .map_err(ApiError::internal)
}

async fn refresh(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<RefreshResponse>> {
    let token = bearer(&headers).ok_or_else(|| ApiError::Unauthorized("Нет токена устройства".into()))?;
    let device = db::device_by_token_hash(&state.pool, &tokens::hash_token(token))
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::Unauthorized("Токен устройства недействителен".into()))?;

    let user = db::user_by_id(&state.pool, device.user_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::Unauthorized("Аккаунт не найден".into()))?;
    if user.status != "active" {
        return Err(ApiError::Forbidden("Аккаунт заблокирован".into()));
    }

    let access_token = tokens::generate_token();
    db::create_access_token(
        &state.pool,
        &tokens::hash_token(&access_token),
        device.id,
        state.config.access_token_ttl,
    )
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(RefreshResponse {
        access_token,
        device_id: device.id,
        access_expires_in: state.config.access_token_ttl.as_secs(),
    }))
}

// --- Подтверждение почты ---

async fn verify_email(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<EmailCode>,
) -> ApiResult<Json<serde_json::Value>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;
    let address = email::normalize(&body.email).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = email::hash(&address, &state.secrets.email_pepper);
    let user = db::user_by_email_hash(&state.pool, &hash)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::BadRequest("Неверный или просроченный код".into()))?;

    if !state.limiter.allow(&format!("verify:{}", user.id), 10) {
        return Err(ApiError::TooManyRequests("Повторите проверку через минуту".into()));
    }
    let ok = db::consume_email_code(&state.pool, user.id, &tokens::hash_token(body.code.trim()))
        .await
        .map_err(ApiError::internal)?;
    if !ok {
        return Err(ApiError::BadRequest("Неверный или просроченный код".into()));
    }
    Ok(Json(serde_json::json!({ "status": "verified" })))
}

async fn resend_code(
    State(state): State<AppState>,
    client: Option<Extension<ClientIp>>,
    Json(body): Json<EmailCode>,
) -> ApiResult<Json<serde_json::Value>> {
    let settings = Settings::load(&state.pool).await?;
    rate_limit(&state, &settings, client)?;

    let address = email::normalize(&body.email).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = email::hash(&address, &state.secrets.email_pepper);
    if let Some(user) = db::user_by_email_hash(&state.pool, &hash)
        .await
        .map_err(ApiError::internal)?
        && !user.email_verified
    {
        send_code(&state, user.id, &address).await?;
    }
    // Ответ одинаков для существующих и несуществующих адресов.
    Ok(Json(serde_json::json!({ "status": "sent" })))
}

// --- Устройства ---

async fn list_devices(
    State(state): State<AppState>,
    Extension(auth): Extension<Auth>,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    let devices = db::list_devices(&state.pool, auth.user_id)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(
        devices
            .into_iter()
            .map(|device| DeviceDto {
                current: device.id == auth.device_id,
                revoked: device.revoked_at.is_some(),
                id: device.id,
                name: device.name_encrypted,
                platform: device.platform,
                created_at: device.created_at,
                last_seen_at: device.last_seen_at,
            })
            .collect(),
    ))
}

async fn rename_device(
    State(state): State<AppState>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<Uuid>,
    Json(body): Json<RenameDevice>,
) -> ApiResult<Json<serde_json::Value>> {
    let (name, _) = device_fields(&body.name, "")?;
    if !db::rename_device(&state.pool, auth.user_id, id, &name)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::NotFound("Устройство не найдено".into()));
    }
    db::audit(
        &state.pool,
        Some(auth.user_id),
        Some(auth.device_id),
        "device.rename",
        serde_json::json!({ "device": id }),
    )
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(serde_json::json!({ "status": "renamed" })))
}

async fn revoke_device(
    State(state): State<AppState>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    if !db::revoke_device(&state.pool, auth.user_id, id)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::NotFound("Устройство не найдено или уже отозвано".into()));
    }
    db::audit(
        &state.pool,
        Some(auth.user_id),
        Some(auth.device_id),
        "device.revoke",
        serde_json::json!({ "device": id }),
    )
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(serde_json::json!({ "status": "revoked" })))
}

async fn revoke_others(
    State(state): State<AppState>,
    Extension(auth): Extension<Auth>,
) -> ApiResult<Json<serde_json::Value>> {
    let count = db::revoke_other_devices(&state.pool, auth.user_id, auth.device_id)
        .await
        .map_err(ApiError::internal)?;
    db::audit(
        &state.pool,
        Some(auth.user_id),
        Some(auth.device_id),
        "device.revoke_others",
        serde_json::json!({ "count": count }),
    )
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(serde_json::json!({ "status": "revoked", "count": count })))
}

// --- Аккаунт ---

async fn account(State(state): State<AppState>, Extension(auth): Extension<Auth>) -> ApiResult<Json<AccountDto>> {
    let settings = Settings::load(&state.pool).await?;
    let user = db::user_by_id(&state.pool, auth.user_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Аккаунт не найден".into()))?;
    let quotas = quotas_for(&state, &settings, &user.plan_id).await?;

    let vaults = db::count_vaults(&state.pool, auth.user_id)
        .await
        .map_err(ApiError::internal)?;
    let devices = db::count_active_devices(&state.pool, auth.user_id)
        .await
        .map_err(ApiError::internal)?;
    let bytes: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(r.size), 0)::bigint FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE v.user_id = $1",
    )
    .bind(auth.user_id)
    .fetch_one(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(AccountDto {
        user_id: user.id,
        email_verified: user.email_verified,
        plan: if settings.plans_enabled {
            user.plan_id
        } else {
            settings.default_plan.clone()
        },
        quotas,
        vaults,
        devices,
        bytes,
    }))
}

async fn delete_account(
    State(state): State<AppState>,
    Extension(auth): Extension<Auth>,
) -> ApiResult<Json<serde_json::Value>> {
    let keys = db::delete_user(&state.pool, auth.user_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Аккаунт не найден".into()))?;

    // Метаданные уже удалены; осиротевшие объекты не должны оставаться в хранилище.
    for key in keys {
        if let Err(error) = state.blobs.delete(&key).await {
            tracing::warn!(%key, %error, "не удалось удалить объект");
        }
    }
    tracing::info!(user = %auth.user_id, "аккаунт удалён со всеми данными");
    Ok(Json(serde_json::json!({ "status": "deleted" })))
}
