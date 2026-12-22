//! Админ-панель: вход по passkey, статистика, конфигурация, пользователи, журнал.
//!
//! Панель не имеет доступа к содержимому баз и не расшифровывает названия.
//! Состояние церемоний WebAuthn хранится в памяти процесса несколько минут;
//! при нескольких экземплярах сервера его нужно вынести в общее хранилище.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use passmanager_sync_protocol::{email, tokens};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, RequestChallengeResponse,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};

use crate::AppState;
use crate::config::Config;
use crate::db::{self, Admin};
use crate::error::{ApiError, ApiResult};
use crate::settings::{Quotas, Settings};

const CEREMONY_TTL: Duration = Duration::from_secs(5 * 60);
const SESSION_COOKIE: &str = "admin_session";

enum Ceremony {
    Registration {
        admin_id: Uuid,
        state: PasskeyRegistration,
        expires: Instant,
    },
    Authentication {
        admin_id: Uuid,
        state: PasskeyAuthentication,
        expires: Instant,
    },
}

pub struct AdminState {
    webauthn: Webauthn,
    ceremonies: Mutex<HashMap<Uuid, Ceremony>>,
}

impl AdminState {
    pub fn new(config: &Config) -> anyhow::Result<Self> {
        let origin = url::Url::parse(&config.admin_rp_origin)
            .map_err(|e| anyhow::anyhow!("ADMIN_RP_ORIGIN должен быть адресом: {e}"))?;
        let webauthn = WebauthnBuilder::new(&config.admin_rp_id, &origin)?
            .rp_name("Passmanager Sync")
            .build()?;
        Ok(Self {
            webauthn,
            ceremonies: Mutex::new(HashMap::new()),
        })
    }

    fn put(&self, ceremony: Ceremony) -> Uuid {
        let id = Uuid::new_v4();
        let mut ceremonies = self.ceremonies.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        ceremonies.retain(|_, ceremony| match ceremony {
            Ceremony::Registration { expires, .. } | Ceremony::Authentication { expires, .. } => *expires > now,
        });
        ceremonies.insert(id, ceremony);
        id
    }

    fn take(&self, id: Uuid) -> Option<Ceremony> {
        let mut ceremonies = self.ceremonies.lock().unwrap_or_else(|e| e.into_inner());
        ceremonies.remove(&id)
    }
}

pub fn router(state: &AppState) -> Router<AppState> {
    let api = Router::new()
        .route("/auth/register/begin", post(register_begin))
        .route("/auth/register/finish", post(register_finish))
        .route("/auth/login/begin", post(login_begin))
        .route("/auth/login/finish", post(login_finish))
        .route("/auth/logout", post(logout))
        .route("/me", get(me))
        .route("/stats", get(stats))
        .route("/config", get(get_config).put(put_config))
        .route("/plans", get(list_plans))
        .route("/plans/{id}", put(update_plan))
        .route("/users", get(list_users))
        .route("/users/{id}/block", post(block_user))
        .route("/users/{id}/unblock", post(unblock_user))
        .route("/users/{id}/plan", put(set_user_plan))
        .route("/users/{id}", delete(delete_user))
        .route("/audit", get(audit_log))
        .layer(middleware::from_fn(require_admin_header));

    // Веб-интерфейс панели: статические файлы, неизвестные пути отдают index.html.
    let dir = state.config.admin_static_dir.clone();
    let index = dir.join("index.html");
    // Монтируется снаружи под `/admin`: маршруты API — на `/api`, остальное — статика.
    Router::new()
        .nest("/api", api)
        .fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)))
}

/// Изменяющие запросы к панели требуют собственный заголовок: браузер не может
/// отправить его из другой страницы, поэтому это защита от CSRF.
async fn require_admin_header(request: Request, next: Next) -> Response {
    let safe = matches!(*request.method(), Method::GET | Method::HEAD);
    if !safe && request.headers().get("x-admin-request").is_none() {
        return ApiError::Forbidden("Нет заголовка X-Admin-Request".into()).into_response();
    }
    next.run(request).await
}

// --- Вспомогательное ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Viewer,
    Operator,
    Admin,
}

impl Role {
    fn parse(value: &str) -> Role {
        match value {
            "admin" => Role::Admin,
            "operator" => Role::Operator,
            _ => Role::Viewer,
        }
    }
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value.to_string())
}

async fn current_admin(state: &AppState, headers: &HeaderMap) -> ApiResult<Admin> {
    let token = session_token(headers).ok_or_else(|| ApiError::Unauthorized("Нет сессии администратора".into()))?;
    db::admin_by_session(&state.pool, &tokens::hash_token(&token))
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::Unauthorized("Сессия администратора истекла".into()))
}

async fn require_role(state: &AppState, headers: &HeaderMap, role: Role) -> ApiResult<Admin> {
    let admin = current_admin(state, headers).await?;
    if Role::parse(&admin.role) < role {
        return Err(ApiError::Forbidden("Недостаточно прав".into()));
    }
    Ok(admin)
}

async fn log(state: &AppState, admin: &Admin, action: &str, params: serde_json::Value) {
    if let Err(error) = db::admin_audit(&state.pool, Some(admin.id), action, params).await {
        tracing::warn!(%error, action, "не удалось записать в журнал администратора");
    }
}

fn session_cookie(token: &str, ttl: Duration, origin: &str) -> String {
    let secure = if origin.starts_with("https://") { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/admin; Max-Age={}{secure}",
        ttl.as_secs()
    )
}

async fn start_session(state: &AppState, admin: &Admin) -> ApiResult<HeaderMap> {
    let token = tokens::generate_token();
    db::create_admin_session(
        &state.pool,
        &tokens::hash_token(&token),
        admin.id,
        state.config.admin_session_ttl,
    )
    .await
    .map_err(ApiError::internal)?;
    db::touch_admin_login(&state.pool, admin.id)
        .await
        .map_err(ApiError::internal)?;

    let mut headers = HeaderMap::new();
    if let Ok(value) = session_cookie(&token, state.config.admin_session_ttl, &state.config.admin_rp_origin).parse() {
        headers.insert(header::SET_COOKIE, value);
    }
    Ok(headers)
}

// --- Вход ---

#[derive(Debug, Deserialize)]
struct RegistrationToken {
    token: String,
}

#[derive(Debug, Deserialize)]
struct RegistrationFinish {
    token: String,
    credential: RegisterPublicKeyCredential,
}

#[derive(Debug, Deserialize)]
struct LoginBegin {
    email: String,
}

#[derive(Debug, Deserialize)]
struct LoginFinish {
    email: String,
    credential: PublicKeyCredential,
}

async fn register_begin(
    State(state): State<AppState>,
    Json(body): Json<RegistrationToken>,
) -> ApiResult<Json<CreationChallengeResponse>> {
    let admin = db::admin_by_registration_token(&state.pool, &tokens::hash_token(body.token.trim()))
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Токен регистрации недействителен или истёк".into()))?;

    let (challenge, ceremony) = state
        .admin
        .webauthn
        .start_passkey_registration(admin.id, &admin.email, &admin.email, None)
        .map_err(|e| ApiError::internal(format!("WebAuthn: {e}")))?;
    state.admin.put(Ceremony::Registration {
        admin_id: admin.id,
        state: ceremony,
        expires: Instant::now() + CEREMONY_TTL,
    });
    Ok(Json(challenge))
}

async fn register_finish(
    State(state): State<AppState>,
    Json(body): Json<RegistrationFinish>,
) -> ApiResult<(HeaderMap, Json<serde_json::Value>)> {
    let admin = db::admin_by_registration_token(&state.pool, &tokens::hash_token(body.token.trim()))
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Токен регистрации недействителен или истёк".into()))?;

    let ceremony = state
        .admin
        .ceremonies
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find_map(|(id, ceremony)| match ceremony {
            Ceremony::Registration { admin_id, .. } if *admin_id == admin.id => Some(*id),
            _ => None,
        })
        .and_then(|id| state.admin.take(id));
    let Some(Ceremony::Registration { state: ceremony, .. }) = ceremony else {
        return Err(ApiError::BadRequest("Регистрация не начата или истекла".into()));
    };

    let passkey = state
        .admin
        .webauthn
        .finish_passkey_registration(&body.credential, &ceremony)
        .map_err(|e| ApiError::BadRequest(format!("Не удалось зарегистрировать passkey: {e}")))?;
    let passkey = serde_json::to_value(passkey).map_err(ApiError::internal)?;
    db::set_admin_passkey(&state.pool, admin.id, passkey)
        .await
        .map_err(ApiError::internal)?;

    let headers = start_session(&state, &admin).await?;
    log(&state, &admin, "admin.register", serde_json::json!({})).await;
    Ok((headers, Json(serde_json::json!({ "status": "registered" }))))
}

async fn login_begin(
    State(state): State<AppState>,
    Json(body): Json<LoginBegin>,
) -> ApiResult<Json<RequestChallengeResponse>> {
    let admin = db::admin_by_email(&state.pool, body.email.trim())
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Администратор не найден".into()))?;
    let passkey: Passkey = admin
        .passkey
        .clone()
        .ok_or_else(|| ApiError::NotFound("У администратора не зарегистрирован passkey".into()))
        .and_then(|value| serde_json::from_value(value).map_err(ApiError::internal))?;

    let (challenge, ceremony) = state
        .admin
        .webauthn
        .start_passkey_authentication(&[passkey])
        .map_err(|e| ApiError::internal(format!("WebAuthn: {e}")))?;
    state.admin.put(Ceremony::Authentication {
        admin_id: admin.id,
        state: ceremony,
        expires: Instant::now() + CEREMONY_TTL,
    });
    Ok(Json(challenge))
}

async fn login_finish(
    State(state): State<AppState>,
    Json(body): Json<LoginFinish>,
) -> ApiResult<(HeaderMap, Json<serde_json::Value>)> {
    let admin = db::admin_by_email(&state.pool, body.email.trim())
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::Unauthorized("Неверные учётные данные".into()))?;

    let ceremony = state
        .admin
        .ceremonies
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find_map(|(id, ceremony)| match ceremony {
            Ceremony::Authentication { admin_id, .. } if *admin_id == admin.id => Some(*id),
            _ => None,
        })
        .and_then(|id| state.admin.take(id));
    let Some(Ceremony::Authentication { state: ceremony, .. }) = ceremony else {
        return Err(ApiError::BadRequest("Вход не начат или истёк".into()));
    };

    state
        .admin
        .webauthn
        .finish_passkey_authentication(&body.credential, &ceremony)
        .map_err(|_| ApiError::Unauthorized("Неверные учётные данные".into()))?;

    let headers = start_session(&state, &admin).await?;
    log(&state, &admin, "admin.login", serde_json::json!({})).await;
    Ok((headers, Json(serde_json::json!({ "status": "authenticated" }))))
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<HeaderMap> {
    if let Some(token) = session_token(&headers) {
        db::delete_admin_session(&state.pool, &tokens::hash_token(&token))
            .await
            .map_err(ApiError::internal)?;
    }
    let mut response = HeaderMap::new();
    if let Ok(value) = session_cookie("", Duration::ZERO, &state.config.admin_rp_origin).parse() {
        response.insert(header::SET_COOKIE, value);
    }
    Ok(response)
}

#[derive(Debug, Serialize)]
struct MeDto {
    id: Uuid,
    email: String,
    role: String,
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<MeDto>> {
    let admin = current_admin(&state, &headers).await?;
    Ok(Json(MeDto {
        id: admin.id,
        email: admin.email,
        role: admin.role,
    }))
}

// --- Статистика ---

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stats {
    users: UsersStats,
    devices: DevicesStats,
    storage: StorageStats,
    traffic: Vec<TrafficDay>,
    reliability: Reliability,
    plans: Vec<PlanUsers>,
    plans_enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UsersStats {
    total: i64,
    new_7d: i64,
    new_30d: i64,
    active_30d: i64,
    blocked: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DevicesStats {
    total: i64,
    active: i64,
    revoked: i64,
    by_platform: Vec<(String, i64)>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StorageStats {
    vaults: i64,
    revisions: i64,
    bytes: i64,
    bytes_7d: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrafficDay {
    day: String,
    uploads: i64,
    downloads: i64,
    bytes_in: i64,
    bytes_out: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Reliability {
    uploads_30d: i64,
    conflicts_30d: i64,
    failed_logins_30d: i64,
}

#[derive(Debug, Serialize)]
struct PlanUsers {
    plan: String,
    users: i64,
}

async fn count(pool: &sqlx::PgPool, sql: &'static str) -> ApiResult<i64> {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .map_err(ApiError::internal)
}

async fn stats(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Stats>> {
    require_role(&state, &headers, Role::Viewer).await?;
    let pool = &state.pool;
    let settings = Settings::load(pool).await?;

    let users = UsersStats {
        total: count(pool, "SELECT count(*) FROM users").await?,
        new_7d: count(
            pool,
            "SELECT count(*) FROM users WHERE created_at > now() - interval '7 days'",
        )
        .await?,
        new_30d: count(
            pool,
            "SELECT count(*) FROM users WHERE created_at > now() - interval '30 days'",
        )
        .await?,
        active_30d: count(
            pool,
            "SELECT count(*) FROM users WHERE last_login_at > now() - interval '30 days'",
        )
        .await?,
        blocked: count(pool, "SELECT count(*) FROM users WHERE status = 'blocked'").await?,
    };

    let by_platform = sqlx::query(
        "SELECT platform, count(*) AS n FROM devices WHERE revoked_at IS NULL GROUP BY platform ORDER BY n DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(ApiError::internal)?
    .into_iter()
    .map(|row| (row.get::<String, _>("platform"), row.get::<i64, _>("n")))
    .collect();
    let devices = DevicesStats {
        total: count(pool, "SELECT count(*) FROM devices").await?,
        active: count(pool, "SELECT count(*) FROM devices WHERE revoked_at IS NULL").await?,
        revoked: count(pool, "SELECT count(*) FROM devices WHERE revoked_at IS NOT NULL").await?,
        by_platform,
    };

    let storage = StorageStats {
        vaults: count(pool, "SELECT count(*) FROM vaults").await?,
        revisions: count(pool, "SELECT count(*) FROM revisions").await?,
        bytes: count(pool, "SELECT COALESCE(sum(size), 0)::bigint FROM revisions").await?,
        bytes_7d: count(
            pool,
            "SELECT COALESCE(sum(size), 0)::bigint FROM revisions WHERE created_at > now() - interval '7 days'",
        )
        .await?,
    };

    let traffic = sqlx::query(
        "SELECT day::text AS day, sum(uploads)::bigint AS uploads, sum(downloads)::bigint AS downloads,
                sum(bytes_in)::bigint AS bytes_in, sum(bytes_out)::bigint AS bytes_out
         FROM usage_daily WHERE day > CURRENT_DATE - 14 GROUP BY day ORDER BY day",
    )
    .fetch_all(pool)
    .await
    .map_err(ApiError::internal)?
    .into_iter()
    .map(|row| TrafficDay {
        day: row.get("day"),
        uploads: row.get("uploads"),
        downloads: row.get("downloads"),
        bytes_in: row.get("bytes_in"),
        bytes_out: row.get("bytes_out"),
    })
    .collect();

    let reliability = Reliability {
        uploads_30d: count(pool, "SELECT count(*) FROM audit_log WHERE action = 'vault.upload' AND created_at > now() - interval '30 days'").await?,
        conflicts_30d: count(pool, "SELECT count(*) FROM audit_log WHERE action = 'vault.conflict' AND created_at > now() - interval '30 days'").await?,
        failed_logins_30d: count(pool, "SELECT count(*) FROM audit_log WHERE action = 'auth.login_failed' AND created_at > now() - interval '30 days'").await?,
    };

    let plans = sqlx::query("SELECT plan_id, count(*) AS n FROM users GROUP BY plan_id ORDER BY n DESC")
        .fetch_all(pool)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .map(|row| PlanUsers {
            plan: row.get("plan_id"),
            users: row.get("n"),
        })
        .collect();

    Ok(Json(Stats {
        users,
        devices,
        storage,
        traffic,
        reliability,
        plans,
        plans_enabled: settings.plans_enabled,
    }))
}

// --- Конфигурация и планы ---

async fn get_config(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Settings>> {
    require_role(&state, &headers, Role::Viewer).await?;
    Ok(Json(Settings::load(&state.pool).await?))
}

async fn put_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(settings): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    let admin = require_role(&state, &headers, Role::Operator).await?;
    settings.validate()?;
    if settings.email_verification {
        state.mailer.ensure_enabled()?;
    }
    if settings.registration == crate::settings::RegistrationMode::Invite {
        return Err(ApiError::BadRequest("Приглашения пока недоступны".into()));
    }
    let current = Settings::load(&state.pool).await?;
    // Веб-кабинет уже реализован. Остальные экспериментальные функции
    // нельзя включить через конфигурацию до появления их реализации.
    let mut allowed_features = current.features;
    allowed_features.web_ui = settings.features.web_ui;
    if settings.features != allowed_features {
        return Err(ApiError::BadRequest("Эти функции пока недоступны".into()));
    }
    if db::plan_quotas(&state.pool, &settings.default_plan)
        .await
        .map_err(ApiError::internal)?
        .is_none()
    {
        return Err(ApiError::BadRequest(format!(
            "Плана «{}» не существует",
            settings.default_plan
        )));
    }

    settings.save(&state.pool).await?;
    log(
        &state,
        &admin,
        "admin.config",
        serde_json::to_value(&settings).unwrap_or_default(),
    )
    .await;
    Ok(Json(settings))
}

#[derive(Debug, Serialize)]
struct PlanDto {
    id: String,
    name: String,
    quotas: Quotas,
}

#[derive(Debug, Deserialize)]
struct PlanInput {
    name: String,
    quotas: Quotas,
}

async fn list_plans(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Vec<PlanDto>>> {
    require_role(&state, &headers, Role::Viewer).await?;
    let plans = db::list_plans(&state.pool).await.map_err(ApiError::internal)?;
    Ok(Json(
        plans
            .into_iter()
            .map(|plan| PlanDto {
                id: plan.id,
                name: plan.name,
                quotas: plan.quotas,
            })
            .collect(),
    ))
}

async fn update_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PlanInput>,
) -> ApiResult<Json<serde_json::Value>> {
    let admin = require_role(&state, &headers, Role::Admin).await?;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::BadRequest(
            "Название плана должно быть от 1 до 100 символов".into(),
        ));
    }
    if !db::update_plan(&state.pool, &id, name, body.quotas)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::NotFound("План не найден".into()));
    }
    log(&state, &admin, "admin.plan", serde_json::json!({ "plan": id })).await;
    Ok(Json(serde_json::json!({ "status": "updated" })))
}

// --- Пользователи ---

#[derive(Debug, Deserialize)]
struct UsersQuery {
    email: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UserDto {
    id: Uuid,
    status: String,
    plan: String,
    email_verified: bool,
    created_at: chrono::DateTime<chrono::Utc>,
    last_login_at: Option<chrono::DateTime<chrono::Utc>>,
    vaults: i64,
    devices: i64,
    bytes: i64,
}

async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Vec<UserDto>>> {
    require_role(&state, &headers, Role::Admin).await?;

    // Поиск идёт по хешу почты: открытый адрес администратору не показывается.
    let filter = match query.email.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            let address = email::normalize(value).map_err(|e| ApiError::BadRequest(e.to_string()))?;
            Some(email::hash(&address, &state.secrets.email_pepper).to_vec())
        }
        None => None,
    };

    let rows = sqlx::query(
        "SELECT u.id, u.status, u.plan_id, u.email_verified, u.created_at, u.last_login_at,
                (SELECT count(*) FROM vaults v WHERE v.user_id = u.id) AS vaults,
                (SELECT count(*) FROM devices d WHERE d.user_id = u.id AND d.revoked_at IS NULL) AS devices,
                (SELECT COALESCE(sum(r.size), 0)::bigint FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE v.user_id = u.id) AS bytes
         FROM users u
         WHERE ($1::bytea IS NULL OR u.email_hash = $1)
         ORDER BY u.created_at DESC LIMIT 100",
    )
    .bind(filter)
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(
        rows.into_iter()
            .map(|row| UserDto {
                id: row.get("id"),
                status: row.get("status"),
                plan: row.get("plan_id"),
                email_verified: row.get("email_verified"),
                created_at: row.get("created_at"),
                last_login_at: row.get("last_login_at"),
                vaults: row.get("vaults"),
                devices: row.get("devices"),
                bytes: row.get("bytes"),
            })
            .collect(),
    ))
}

async fn set_status(
    state: &AppState,
    headers: HeaderMap,
    id: Uuid,
    status: &str,
) -> ApiResult<Json<serde_json::Value>> {
    let admin = require_role(state, &headers, Role::Admin).await?;
    if !db::set_user_status(&state.pool, id, status)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::NotFound("Пользователь не найден".into()));
    }
    log(
        state,
        &admin,
        "admin.user_status",
        serde_json::json!({ "user": id, "status": status }),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": status })))
}

async fn block_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    set_status(&state, headers, id, "blocked").await
}

async fn unblock_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    set_status(&state, headers, id, "active").await
}

#[derive(Debug, Deserialize)]
struct UserPlan {
    plan: String,
}

async fn set_user_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<UserPlan>,
) -> ApiResult<Json<serde_json::Value>> {
    let admin = require_role(&state, &headers, Role::Admin).await?;
    if db::plan_quotas(&state.pool, &body.plan)
        .await
        .map_err(ApiError::internal)?
        .is_none()
    {
        return Err(ApiError::BadRequest("Плана не существует".into()));
    }
    if !db::set_user_plan(&state.pool, id, &body.plan)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::NotFound("Пользователь не найден".into()));
    }
    log(
        &state,
        &admin,
        "admin.user_plan",
        serde_json::json!({ "user": id, "plan": body.plan }),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "updated" })))
}

async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let admin = require_role(&state, &headers, Role::Admin).await?;
    let keys = db::delete_user(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound("Пользователь не найден".into()))?;
    for key in keys {
        if let Err(error) = state.blobs.delete(&key).await {
            tracing::warn!(%key, %error, "не удалось удалить объект");
        }
    }
    log(&state, &admin, "admin.user_delete", serde_json::json!({ "user": id })).await;
    Ok(Json(serde_json::json!({ "status": "deleted" })))
}

// --- Журнал ---

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminAuditDto {
    id: i64,
    admin: Option<String>,
    action: String,
    params: serde_json::Value,
    created_at: chrono::DateTime<chrono::Utc>,
}

async fn audit_log(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Vec<AdminAuditDto>>> {
    require_role(&state, &headers, Role::Viewer).await?;
    let rows = sqlx::query(
        "SELECT l.id, a.email, l.action, l.params, l.created_at
         FROM admin_audit_log l LEFT JOIN admin_users a ON a.id = l.admin_id
         ORDER BY l.created_at DESC LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(
        rows.into_iter()
            .map(|row| AdminAuditDto {
                id: row.get("id"),
                admin: row.get("email"),
                action: row.get("action"),
                params: row.get("params"),
                created_at: row.get("created_at"),
            })
            .collect(),
    ))
}

/// Состояние админ-панели в общем состоянии приложения.
pub type SharedAdminState = Arc<AdminState>;

#[cfg(test)]
mod cookie_tests {
    use super::*;
    #[test]
    fn production_admin_cookie_is_secure_and_scoped() {
        for ttl in [Duration::from_secs(60), Duration::ZERO] {
            let cookie = session_cookie("test", ttl, "https://admin.example.com");
            for flag in ["HttpOnly", "SameSite=Strict", "Path=/admin", "Secure"] {
                assert!(cookie.contains(flag));
            }
        }
    }
}
