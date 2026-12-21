//! Доступ к API: долгоживущий токен устройства и короткоживущий токен доступа.
//!
//! Токен устройства хранится у клиента в системном хранилище ключей и нужен
//! только для получения нового токена доступа. Токен доступа проверяется
//! при каждом запросе, поэтому отзыв устройства закрывает доступ сразу.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::Response;
use passmanager_sync_protocol::tokens;
use uuid::Uuid;

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::settings::Quotas;
use crate::AppState;

/// Кто выполняет запрос: пользователь и устройство.
#[derive(Debug, Clone)]
pub struct Auth {
    pub user_id: Uuid,
    pub device_id: Uuid,
    /// План пользователя из базы; при выключенных тарифах не применяется.
    pub plan_id: String,
}

/// Адрес клиента для ограничения частоты запросов.
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub std::net::IpAddr);

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Проверяет токен доступа и передаёт обработчику владельца запроса.
pub async fn require_auth(State(state): State<AppState>, mut request: Request, next: Next) -> ApiResult<Response> {
    let token = bearer(request.headers()).ok_or_else(|| ApiError::Unauthorized("Нет токена доступа".into()))?;
    let row = db::auth_by_access_token(&state.pool, &tokens::hash_token(token))
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::Unauthorized("Токен доступа недействителен или истёк".into()))?;

    if row.status != "active" {
        return Err(ApiError::Forbidden("Аккаунт заблокирован".into()));
    }

    // Ошибка обновления времени активности не должна ломать запрос.
    let _ = db::touch_device(&state.pool, row.device_id).await;
    request.extensions_mut().insert(Auth {
        user_id: row.user_id,
        device_id: row.device_id,
        plan_id: row.plan_id,
    });
    Ok(next.run(request).await)
}

pub struct IssuedDevice {
    pub device_id: Uuid,
    pub device_token: String,
    pub access_token: String,
}

/// Регистрирует устройство и выдаёт ему токены.
pub async fn issue_device(
    state: &AppState,
    user_id: Uuid,
    name_encrypted: &str,
    platform: &str,
    quotas: Quotas,
) -> ApiResult<IssuedDevice> {
    let used = db::count_active_devices(&state.pool, user_id).await.map_err(ApiError::internal)?;
    if !quotas.allows(quotas.max_devices, used) {
        return Err(ApiError::Forbidden(format!(
            "Достигнут лимит устройств ({})",
            quotas.max_devices
        )));
    }

    let device_id = Uuid::new_v4();
    let device_token = tokens::generate_token();
    let access_token = tokens::generate_token();

    db::create_device(
        &state.pool,
        device_id,
        user_id,
        &tokens::hash_token(&device_token),
        name_encrypted,
        platform,
    )
    .await
    .map_err(ApiError::internal)?;
    db::create_access_token(
        &state.pool,
        &tokens::hash_token(&access_token),
        device_id,
        state.config.access_token_ttl,
    )
    .await
    .map_err(ApiError::internal)?;

    Ok(IssuedDevice {
        device_id,
        device_token,
        access_token,
    })
}
