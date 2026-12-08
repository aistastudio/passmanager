//! HTTP API версии 1.
//!
//! | Метод | Путь | Назначение |
//! | --- | --- | --- |
//! | GET | /v1/health | проверка живости |
//! | GET | /v1/config | публичная конфигурация |
//! | POST | /v1/vaults | создать базу (тело — первый блоб) |
//! | GET | /v1/vaults | список баз |
//! | GET | /v1/vaults/{id} | метаданные базы |
//! | GET | /v1/vaults/{id}/blob | блоб (по умолчанию текущая ревизия) |
//! | PUT | /v1/vaults/{id}/blob | новая ревизия, `If-Match: N` или `If-Match: *` |
//! | GET | /v1/vaults/{id}/revisions | история ревизий |
//! | POST | /v1/vaults/{id}/revisions/{n}/restore | восстановить ревизию |
//! | DELETE | /v1/vaults/{id} | удалить базу |

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::db::{self, Append, RevisionRow, VaultRow};
use crate::error::{ApiError, ApiResult};
use crate::storage::StorageError;
use crate::AppState;

pub const HEADER_SHA256: &str = "x-content-sha256";
pub const HEADER_DEVICE: &str = "x-device-id";
pub const HEADER_NAME: &str = "x-vault-name";
pub const HEADER_REVISION: &str = "x-revision";

pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/v1/vaults", post(create_vault).get(list_vaults))
        .route("/v1/vaults/{id}", get(get_vault).delete(delete_vault))
        .route("/v1/vaults/{id}/blob", get(get_blob).put(put_blob))
        .route("/v1/vaults/{id}/revisions", get(list_revisions))
        .route("/v1/vaults/{id}/revisions/{revision}/restore", post(restore_revision))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_token));

    // Запас на заголовки и служебные байты сверх размера блоба.
    let body_limit = state.config.max_blob_bytes.saturating_add(64 * 1024);

    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/config", get(public_config))
        .merge(protected)
        .layer(DefaultBodyLimit::max(body_limit))
        .with_state(state)
}

// --- DTO ---

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultMeta {
    pub id: Uuid,
    pub name: String,
    pub revision: i64,
    pub size: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<VaultRow> for VaultMeta {
    fn from(row: VaultRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            revision: row.current_revision,
            size: row.size,
            sha256: row.sha256,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionMeta {
    pub revision: i64,
    pub sha256: String,
    pub size: i64,
    pub device_id: String,
    pub restored_from: Option<i64>,
    pub created_at: DateTime<Utc>,
}

impl From<RevisionRow> for RevisionMeta {
    fn from(row: RevisionRow) -> Self {
        Self {
            revision: row.revision,
            sha256: row.sha256,
            size: row.size,
            device_id: row.device_id,
            restored_from: row.restored_from,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicConfig {
    api_version: u32,
    /// На этапе 0 аккаунтов нет: доступ по общему токену.
    accounts: bool,
    max_blob_bytes: usize,
    server_version: &'static str,
}

#[derive(Debug, Deserialize)]
struct BlobQuery {
    revision: Option<i64>,
}

// --- Вспомогательное ---

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Проверяет, что тело совпадает с заявленной контрольной суммой.
fn verify_sha(headers: &HeaderMap, body: &Bytes) -> ApiResult<String> {
    let declared = header_str(headers, HEADER_SHA256)
        .ok_or_else(|| ApiError::BadRequest(format!("Нет заголовка {HEADER_SHA256}")))?
        .to_ascii_lowercase();
    if !is_sha256_hex(&declared) {
        return Err(ApiError::BadRequest(format!("Заголовок {HEADER_SHA256} должен содержать 64 hex-символа")));
    }
    let actual = sha256_hex(body);
    if actual != declared {
        return Err(ApiError::BadRequest("Контрольная сумма тела не совпала с заголовком".into()));
    }
    Ok(actual)
}

/// `If-Match: N` — обычная отправка, `If-Match: *` — принудительная.
fn parse_if_match(headers: &HeaderMap) -> ApiResult<Option<i64>> {
    let raw = header_str(headers, "if-match")
        .ok_or_else(|| ApiError::PreconditionRequired("Нужен заголовок If-Match: <ревизия> или If-Match: *".into()))?;
    let value = raw.trim_matches('"');
    if value == "*" {
        return Ok(None);
    }
    value
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .map(Some)
        .ok_or_else(|| ApiError::BadRequest(format!("Некорректный If-Match: {raw}")))
}

fn device_id(headers: &HeaderMap) -> String {
    let raw = header_str(headers, HEADER_DEVICE).unwrap_or_default();
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    if cleaned.is_empty() { "unknown".to_string() } else { cleaned }
}

fn decode_name(headers: &HeaderMap) -> String {
    let raw = header_str(headers, HEADER_NAME).unwrap_or_default();
    percent_decode_str(raw).decode_utf8_lossy().trim().chars().take(200).collect()
}

/// Ключ объекта в хранилище. Ревизия в ключе не участвует: номер ревизии
/// назначается в транзакции, а ключ должен быть уникальным заранее,
/// чтобы проигравшая при гонке загрузка удаляла только свой объект.
fn object_key(vault_id: Uuid) -> String {
    format!("vaults/{vault_id}/{}.kdbx", Uuid::new_v4())
}

fn check_size(state: &AppState, size: usize) -> ApiResult<()> {
    if size == 0 {
        return Err(ApiError::BadRequest("Пустой файл".into()));
    }
    if size > state.config.max_blob_bytes {
        return Err(ApiError::TooLarge(format!(
            "Файл {} байт больше допустимых {} байт",
            size, state.config.max_blob_bytes
        )));
    }
    Ok(())
}

async fn load_blob(state: &AppState, revision: &RevisionRow) -> ApiResult<Bytes> {
    let data = state.blobs.get(&revision.object_key).await.map_err(|error| match error {
        StorageError::NotFound(key) => ApiError::internal(format!("объект {key} отсутствует в хранилище")),
        StorageError::Other(message) => ApiError::internal(message),
    })?;
    // Сверяем то, что отдаём, с тем, что записали: защита от повреждения в хранилище.
    if sha256_hex(&data) != revision.sha256 {
        return Err(ApiError::internal(format!(
            "контрольная сумма объекта ревизии {} не совпала",
            revision.revision
        )));
    }
    Ok(data)
}

fn not_found_vault(id: Uuid) -> ApiError {
    ApiError::NotFound(format!("База {id} не найдена"))
}

// --- Обработчики ---

async fn health(State(state): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    sqlx::query("SELECT 1")
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

async fn public_config(State(state): State<AppState>) -> Json<PublicConfig> {
    Json(PublicConfig {
        api_version: 1,
        accounts: false,
        max_blob_bytes: state.config.max_blob_bytes,
        server_version: env!("CARGO_PKG_VERSION"),
    })
}

async fn require_token(State(state): State<AppState>, request: Request, next: Next) -> ApiResult<Response> {
    let provided = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();

    let expected = state.config.shared_token.as_bytes();
    let matches = provided.len() == expected.len() && bool::from(provided.as_bytes().ct_eq(expected));
    if !matches {
        return Err(ApiError::Unauthorized("Неверный или отсутствующий токен".into()));
    }
    Ok(next.run(request).await)
}

async fn create_vault(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, HeaderMap, Json<VaultMeta>)> {
    check_size(&state, body.len())?;
    let sha = verify_sha(&headers, &body)?;
    let name = decode_name(&headers);
    let device = device_id(&headers);
    let id = Uuid::new_v4();
    let key = object_key(id);
    let size = body.len() as i64;

    state.blobs.put(&key, body).await.map_err(ApiError::internal)?;

    let created = db::create_vault(&state.pool, id, &name, &key, &sha, size, &device).await;
    let vault = match created {
        Ok(vault) => vault,
        Err(error) => {
            let _ = state.blobs.delete(&key).await;
            return Err(ApiError::internal(error));
        }
    };

    let mut response_headers = HeaderMap::new();
    if let Ok(location) = format!("/v1/vaults/{id}").parse() {
        response_headers.insert(header::LOCATION, location);
    }
    Ok((StatusCode::CREATED, response_headers, Json(vault.into())))
}

async fn list_vaults(State(state): State<AppState>) -> ApiResult<Json<Vec<VaultMeta>>> {
    let vaults = db::list_vaults(&state.pool).await.map_err(ApiError::internal)?;
    Ok(Json(vaults.into_iter().map(VaultMeta::from).collect()))
}

async fn get_vault(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<VaultMeta>> {
    let vault = db::get_vault(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| not_found_vault(id))?;
    Ok(Json(vault.into()))
}

async fn delete_vault(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let keys = db::delete_vault(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| not_found_vault(id))?;

    // Метаданные уже удалены; осиротевшие объекты не должны оставаться в хранилище.
    for key in keys {
        if let Err(error) = state.blobs.delete(&key).await {
            tracing::warn!(%key, %error, "не удалось удалить объект");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn put_blob(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<VaultMeta>> {
    let if_match = parse_if_match(&headers)?;
    check_size(&state, body.len())?;
    let sha = verify_sha(&headers, &body)?;
    let device = device_id(&headers);
    let size = body.len() as i64;
    let key = object_key(id);

    // Сначала объект, затем строка в базе: в истории не бывает ревизий без блоба.
    state.blobs.put(&key, body.clone()).await.map_err(ApiError::internal)?;

    let appended = db::append_revision(&state.pool, id, if_match, &key, &sha, size, &device, None).await;
    match appended {
        Ok(Append::Created(vault)) => Ok(Json(vault.into())),
        Ok(Append::Conflict { current_revision }) => {
            let _ = state.blobs.delete(&key).await;
            Err(ApiError::Conflict { current_revision })
        }
        Ok(Append::Missing) => {
            let _ = state.blobs.delete(&key).await;
            Err(not_found_vault(id))
        }
        Err(error) => {
            let _ = state.blobs.delete(&key).await;
            Err(ApiError::internal(error))
        }
    }
}

async fn get_blob(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(query): Query<BlobQuery>,
) -> ApiResult<Response> {
    let revision_number = match query.revision {
        Some(number) => number,
        None => {
            db::get_vault(&state.pool, id)
                .await
                .map_err(ApiError::internal)?
                .ok_or_else(|| not_found_vault(id))?
                .current_revision
        }
    };

    let revision = db::get_revision(&state.pool, id, revision_number)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Ревизия {revision_number} базы {id} не найдена")))?;

    let data = load_blob(&state, &revision).await?;

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/octet-stream".parse().expect("статичное значение"));
    headers.insert(HEADER_REVISION, revision.revision.to_string().parse().expect("число"));
    headers.insert(HEADER_SHA256, revision.sha256.parse().expect("hex"));
    Ok((headers, data).into_response())
}

async fn list_revisions(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<RevisionMeta>>> {
    if db::get_vault(&state.pool, id)
        .await
        .map_err(ApiError::internal)?
        .is_none()
    {
        return Err(not_found_vault(id));
    }
    let revisions = db::list_revisions(&state.pool, id).await.map_err(ApiError::internal)?;
    Ok(Json(revisions.into_iter().map(RevisionMeta::from).collect()))
}

async fn restore_revision(
    State(state): State<AppState>,
    Path((id, number)): Path<(Uuid, i64)>,
    headers: HeaderMap,
) -> ApiResult<Json<VaultMeta>> {
    let source = db::get_revision(&state.pool, id, number)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::NotFound(format!("Ревизия {number} базы {id} не найдена")))?;

    let data = load_blob(&state, &source).await?;
    let key = object_key(id);
    state.blobs.put(&key, data).await.map_err(ApiError::internal)?;

    let device = device_id(&headers);
    let appended = db::append_revision(
        &state.pool,
        id,
        None,
        &key,
        &source.sha256,
        source.size,
        &device,
        Some(number),
    )
    .await;

    match appended {
        Ok(Append::Created(vault)) => Ok(Json(vault.into())),
        Ok(Append::Missing) => {
            let _ = state.blobs.delete(&key).await;
            Err(not_found_vault(id))
        }
        Ok(Append::Conflict { current_revision }) => {
            let _ = state.blobs.delete(&key).await;
            Err(ApiError::Conflict { current_revision })
        }
        Err(error) => {
            let _ = state.blobs.delete(&key).await;
            Err(ApiError::internal(error))
        }
    }
}
