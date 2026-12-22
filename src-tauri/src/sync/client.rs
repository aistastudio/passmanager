//! HTTP-клиент сервера синхронизации (API v1).
//!
//! Запросы выполняются с короткоживущим токеном доступа; когда он истекает,
//! клиент сам обновляет его по долгоживущему токену устройства.

use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::sync::sha256_hex;

const HEADER_SHA256: &str = "x-content-sha256";
const HEADER_NAME: &str = "x-vault-name";
const HEADER_REVISION: &str = "x-revision";

/// Условие отправки: обычная — только если сервер на указанной ревизии,
/// принудительная — новая ревизия создаётся в любом случае.
#[derive(Debug, Clone, Copy)]
pub enum IfMatch {
    Revision(i64),
    Force,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVault {
    pub id: String,
    /// Название, зашифрованное клиентом.
    pub name: String,
    pub revision: i64,
    pub size: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRevision {
    pub revision: i64,
    pub sha256: String,
    pub size: i64,
    pub device_id: String,
    pub restored_from: Option<i64>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub api_version: u32,
    pub registration: String,
    pub email_verification: bool,
    pub plans_enabled: bool,
    pub maintenance: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthTokens {
    /// `authenticated` или `verification_required`.
    pub status: String,
    pub user_id: Option<String>,
    pub device_id: Option<String>,
    pub access_token: Option<String>,
    pub device_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    /// Название, зашифрованное клиентом.
    pub name: String,
    pub platform: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub revoked: bool,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quotas {
    pub max_devices: i64,
    pub max_vaults: i64,
    pub max_vault_bytes: i64,
    pub max_revisions: i64,
    pub retention_days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub user_id: String,
    pub email_verified: bool,
    pub plan: String,
    pub quotas: Quotas,
    pub vaults: i64,
    pub devices: i64,
    pub bytes: i64,
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Debug, Deserialize)]
struct ErrorDetail {
    code: String,
    message: String,
    #[serde(default, rename = "currentRevision", alias = "current_revision")]
    current_revision: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterStartResponse {
    response: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginStartResponse {
    session_id: String,
    response: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshResponse {
    access_token: String,
}

#[derive(Debug)]
pub enum PushOutcome {
    Created(RemoteVault),
    /// На сервере уже другая ревизия.
    Conflict {
        current_revision: i64,
    },
}

/// Результат регистрации или входа на стороне клиента.
#[derive(Debug)]
pub struct AuthOutcome {
    pub tokens: AuthTokens,
    /// Ключ для шифрования названий; сервер его не знает.
    pub export_key: Vec<u8>,
    /// Публичный ключ сервера: запоминается и сверяется при следующем входе.
    pub server_public_key: Vec<u8>,
}

pub struct SyncClient {
    http: Client,
    base: String,
    device_token: Option<String>,
    access: Mutex<Option<String>>,
}

/// Тяжёлая криптография (Argon2 в OPAQUE) выполняется вне потока асинхронного runtime.
async fn blocking<T: Send + 'static>(task: impl FnOnce() -> AppResult<T> + Send + 'static) -> AppResult<T> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|e| AppError::internal(format!("Задача не выполнена: {e}")))?
}

fn decode(value: &str) -> AppResult<Vec<u8>> {
    STANDARD
        .decode(value)
        .map_err(|_| AppError::new("sync_protocol", "Сервер вернул некорректный Base64"))
}

fn network(error: reqwest::Error) -> AppError {
    AppError::new("sync_network", format!("Сервер синхронизации недоступен: {error}"))
}

impl SyncClient {
    /// Клиент без токена устройства может только регистрироваться и входить.
    pub fn new(base_url: &str, device_token: Option<String>) -> AppResult<Self> {
        let url = reqwest::Url::parse(base_url).map_err(|_| AppError::invalid("Некорректный адрес сервера"))?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(url.scheme() == "https" || (local && url.scheme() == "http"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(AppError::invalid(
                "Используйте HTTPS. HTTP допускается только для localhost.",
            ));
        }
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| AppError::internal(format!("Не удалось создать HTTP-клиент: {e}")))?;
        Ok(Self {
            http,
            base: url.as_str().trim_end_matches('/').to_string(),
            device_token,
            access: Mutex::new(None),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    async fn send(&self, request: RequestBuilder) -> AppResult<reqwest::Response> {
        request.send().await.map_err(network)
    }

    /// Превращает неуспешный ответ в ошибку приложения.
    async fn error(response: reqwest::Response) -> AppError {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<ErrorBody>(&body).ok().map(|b| b.error);
        let message = detail
            .as_ref()
            .map(|d| d.message.clone())
            .unwrap_or_else(|| body.chars().take(200).collect());

        match status {
            StatusCode::UNAUTHORIZED => AppError::new("sync_unauthorized", format!("Сервер: {message}")),
            StatusCode::FORBIDDEN => AppError::new("sync_forbidden", format!("Сервер: {message}")),
            StatusCode::NOT_FOUND => AppError::new("sync_not_found", format!("Сервер: {message}")),
            StatusCode::CONFLICT => AppError::new("sync_conflict", format!("Сервер: {message}")),
            StatusCode::PAYLOAD_TOO_LARGE => AppError::new("sync_too_large", format!("Сервер: {message}")),
            StatusCode::TOO_MANY_REQUESTS => AppError::new("sync_rate_limit", format!("Сервер: {message}")),
            _ => AppError::new(
                "sync_server",
                format!(
                    "Ошибка сервера ({}{}): {message}",
                    status.as_u16(),
                    detail.as_ref().map(|d| format!(" {}", d.code)).unwrap_or_default()
                ),
            ),
        }
    }

    async fn ok(response: reqwest::Response) -> AppResult<reqwest::Response> {
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(Self::error(response).await)
        }
    }

    async fn json<T: DeserializeOwned>(response: reqwest::Response) -> AppResult<T> {
        response
            .json::<T>()
            .await
            .map_err(|e| AppError::new("sync_protocol", format!("Не удалось разобрать ответ сервера: {e}")))
    }

    async fn post_json<T: DeserializeOwned>(&self, path: &str, body: serde_json::Value) -> AppResult<T> {
        let response = self.send(self.http.post(self.url(path)).json(&body)).await?;
        Self::json(Self::ok(response).await?).await
    }

    /// Новый токен доступа по токену устройства.
    async fn refresh(&self) -> AppResult<String> {
        let device_token = self
            .device_token
            .as_deref()
            .ok_or_else(|| AppError::new("sync_not_logged_in", "Нет входа в аккаунт"))?;
        let response = self
            .send(self.http.post(self.url("/v1/auth/refresh")).bearer_auth(device_token))
            .await?;
        let body: RefreshResponse = Self::json(Self::ok(response).await?).await?;
        *self.access.lock().unwrap_or_else(|e| e.into_inner()) = Some(body.access_token.clone());
        Ok(body.access_token)
    }

    /// Выполняет запрос с токеном доступа; при истечении токена обновляет его и повторяет.
    async fn authorized(&self, make: impl Fn(&str) -> RequestBuilder) -> AppResult<reqwest::Response> {
        let cached = self.access.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let token = match cached {
            Some(token) => token,
            None => self.refresh().await?,
        };

        let response = self.send(make(&token)).await?;
        if response.status() == StatusCode::UNAUTHORIZED && self.device_token.is_some() {
            let token = self.refresh().await?;
            return self.send(make(&token)).await;
        }
        Ok(response)
    }

    // --- Публичные маршруты ---

    pub async fn server_config(&self) -> AppResult<ServerConfig> {
        let response = self.send(self.http.get(self.url("/v1/config"))).await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn register(&self, email: &str, password: &[u8]) -> AppResult<AuthOutcome> {
        let email = email.trim().to_lowercase();
        let (request, state) = passmanager_sync_protocol::opaque::client_registration_start(password)?;
        let start: RegisterStartResponse = self
            .post_json(
                "/v1/auth/register/start",
                serde_json::json!({ "email": email, "request": STANDARD.encode(&request) }),
            )
            .await?;
        let response = decode(&start.response)?;

        let secret = password.to_vec();
        let address = email.clone();
        let result = blocking(move || {
            Ok(passmanager_sync_protocol::opaque::client_registration_finish(
                &secret, &state, &response, &address,
            )?)
        })
        .await?;

        let tokens: AuthTokens = self
            .post_json(
                "/v1/auth/register/finish",
                serde_json::json!({
                    "email": email,
                    "upload": STANDARD.encode(&result.upload),
                    "platform": platform(),
                }),
            )
            .await?;
        Ok(AuthOutcome {
            tokens,
            export_key: result.export_key,
            server_public_key: result.server_public_key,
        })
    }

    pub async fn login(&self, email: &str, password: &[u8]) -> AppResult<AuthOutcome> {
        let email = email.trim().to_lowercase();
        let (request, state) = passmanager_sync_protocol::opaque::client_login_start(password)?;
        let start: LoginStartResponse = self
            .post_json(
                "/v1/auth/login/start",
                serde_json::json!({ "email": email, "request": STANDARD.encode(&request) }),
            )
            .await?;
        let response = decode(&start.response)?;

        let secret = password.to_vec();
        let address = email.clone();
        let result = blocking(move || {
            Ok(passmanager_sync_protocol::opaque::client_login_finish(
                &secret, &state, &response, &address,
            )?)
        })
        .await?;

        let tokens: AuthTokens = self
            .post_json(
                "/v1/auth/login/finish",
                serde_json::json!({
                    "sessionId": start.session_id,
                    "finalization": STANDARD.encode(&result.finalization),
                    "platform": platform(),
                }),
            )
            .await?;
        Ok(AuthOutcome {
            tokens,
            export_key: result.export_key,
            server_public_key: result.server_public_key,
        })
    }

    pub async fn verify_email(&self, email: &str, code: &str) -> AppResult<()> {
        let _: serde_json::Value = self
            .post_json("/v1/auth/verify", serde_json::json!({ "email": email, "code": code }))
            .await?;
        Ok(())
    }

    pub async fn resend_code(&self, email: &str) -> AppResult<()> {
        let _: serde_json::Value = self
            .post_json("/v1/auth/verify/resend", serde_json::json!({ "email": email }))
            .await?;
        Ok(())
    }

    // --- Аккаунт и устройства ---

    pub async fn account(&self) -> AppResult<AccountInfo> {
        let url = self.url("/v1/account");
        let response = self
            .authorized(|token| self.http.get(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn delete_account(&self) -> AppResult<()> {
        let url = self.url("/v1/account");
        Self::ok(
            self.authorized(|token| self.http.delete(url.clone()).bearer_auth(token))
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn devices(&self) -> AppResult<Vec<DeviceInfo>> {
        let url = self.url("/v1/devices");
        let response = self
            .authorized(|token| self.http.get(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn rename_device(&self, id: &str, name_encrypted: &str) -> AppResult<()> {
        let url = self.url(&format!("/v1/devices/{id}"));
        let body = serde_json::json!({ "name": name_encrypted });
        Self::ok(
            self.authorized(|token| self.http.patch(url.clone()).bearer_auth(token).json(&body))
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn revoke_device(&self, id: &str) -> AppResult<()> {
        let url = self.url(&format!("/v1/devices/{id}"));
        Self::ok(
            self.authorized(|token| self.http.delete(url.clone()).bearer_auth(token))
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn revoke_other_devices(&self) -> AppResult<()> {
        let url = self.url("/v1/devices");
        Self::ok(
            self.authorized(|token| self.http.delete(url.clone()).bearer_auth(token))
                .await?,
        )
        .await?;
        Ok(())
    }

    // --- Базы ---

    pub async fn create_vault(&self, data: Vec<u8>, name_encrypted: &str) -> AppResult<RemoteVault> {
        let url = self.url("/v1/vaults");
        let sha = sha256_hex(&data);
        let name = utf8_percent_encode(name_encrypted, NON_ALPHANUMERIC).to_string();
        let response = self
            .authorized(|token| {
                self.http
                    .post(url.clone())
                    .bearer_auth(token)
                    .header(HEADER_SHA256, &sha)
                    .header(HEADER_NAME, &name)
                    .body(data.clone())
            })
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn list_vaults(&self) -> AppResult<Vec<RemoteVault>> {
        let url = self.url("/v1/vaults");
        let response = self
            .authorized(|token| self.http.get(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn get_vault(&self, id: &str) -> AppResult<RemoteVault> {
        let url = self.url(&format!("/v1/vaults/{id}"));
        let response = self
            .authorized(|token| self.http.get(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn delete_vault(&self, id: &str) -> AppResult<()> {
        let url = self.url(&format!("/v1/vaults/{id}"));
        Self::ok(
            self.authorized(|token| self.http.delete(url.clone()).bearer_auth(token))
                .await?,
        )
        .await?;
        Ok(())
    }

    /// Скачивает блоб и сверяет его с контрольной суммой из заголовка ответа.
    pub async fn download(&self, id: &str, revision: Option<i64>) -> AppResult<(i64, Vec<u8>)> {
        let url = self.url(&format!("/v1/vaults/{id}/blob"));
        let response = Self::ok(
            self.authorized(|token| {
                let request = self.http.get(url.clone()).bearer_auth(token);
                match revision {
                    Some(revision) => request.query(&[("revision", revision)]),
                    None => request,
                }
            })
            .await?,
        )
        .await?;

        let header = |name: &str| -> AppResult<String> {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.to_string())
                .ok_or_else(|| AppError::new("sync_protocol", format!("В ответе нет заголовка {name}")))
        };
        let expected = header(HEADER_SHA256)?;
        let revision: i64 = header(HEADER_REVISION)?
            .parse()
            .map_err(|_| AppError::new("sync_protocol", "Некорректный номер ревизии в ответе"))?;

        let data = response
            .bytes()
            .await
            .map_err(|e| AppError::new("sync_network", format!("Не удалось скачать файл: {e}")))?
            .to_vec();

        if sha256_hex(&data) != expected.to_ascii_lowercase() {
            return Err(AppError::new(
                "sync_integrity",
                "Контрольная сумма скачанного файла не совпала с заявленной сервером",
            ));
        }
        Ok((revision, data))
    }

    pub async fn upload(&self, id: &str, data: Vec<u8>, if_match: IfMatch) -> AppResult<PushOutcome> {
        let url = self.url(&format!("/v1/vaults/{id}/blob"));
        let sha = sha256_hex(&data);
        let condition = match if_match {
            IfMatch::Revision(revision) => revision.to_string(),
            IfMatch::Force => "*".to_string(),
        };

        let response = self
            .authorized(|token| {
                self.http
                    .put(url.clone())
                    .bearer_auth(token)
                    .header(HEADER_SHA256, &sha)
                    .header("if-match", &condition)
                    .body(data.clone())
            })
            .await?;

        match response.status() {
            StatusCode::OK => Ok(PushOutcome::Created(Self::json(response).await?)),
            StatusCode::CONFLICT => {
                let body = response.text().await.unwrap_or_default();
                let current = serde_json::from_str::<ErrorBody>(&body)
                    .ok()
                    .and_then(|b| b.error.current_revision)
                    .ok_or_else(|| AppError::new("sync_protocol", "Сервер сообщил о конфликте без текущей ревизии"))?;
                Ok(PushOutcome::Conflict {
                    current_revision: current,
                })
            }
            _ => Err(Self::error(response).await),
        }
    }

    pub async fn revisions(&self, id: &str) -> AppResult<Vec<RemoteRevision>> {
        let url = self.url(&format!("/v1/vaults/{id}/revisions"));
        let response = self
            .authorized(|token| self.http.get(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }

    pub async fn restore(&self, id: &str, revision: i64) -> AppResult<RemoteVault> {
        let url = self.url(&format!("/v1/vaults/{id}/revisions/{revision}/restore"));
        let response = self
            .authorized(|token| self.http.post(url.clone()).bearer_auth(token))
            .await?;
        Self::json(Self::ok(response).await?).await
    }
}

/// Платформа устройства для списка устройств в аккаунте.
pub fn platform() -> &'static str {
    std::env::consts::OS
}
