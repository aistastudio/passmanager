//! HTTP-клиент сервера синхронизации (API v1).

use std::time::Duration;

use chrono::{DateTime, Utc};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::sync::sha256_hex;

const HEADER_SHA256: &str = "x-content-sha256";
const HEADER_DEVICE: &str = "x-device-id";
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

#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Debug, Deserialize)]
struct ErrorDetail {
    code: String,
    message: String,
    #[serde(default)]
    current_revision: Option<i64>,
}

#[derive(Debug)]
pub enum PushOutcome {
    Created(RemoteVault),
    /// На сервере уже другая ревизия.
    Conflict { current_revision: i64 },
}

#[derive(Clone)]
pub struct SyncClient {
    http: Client,
    base: String,
    token: String,
    device_id: String,
}

impl SyncClient {
    pub fn new(base_url: &str, token: &str, device_id: &str) -> AppResult<Self> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| AppError::internal(format!("Не удалось создать HTTP-клиент: {e}")))?;
        Ok(Self {
            http,
            base: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            device_id: device_id.to_string(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn auth(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        request
            .bearer_auth(&self.token)
            .header(HEADER_DEVICE, &self.device_id)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> AppResult<reqwest::Response> {
        request
            .send()
            .await
            .map_err(|e| AppError::new("sync_network", format!("Сервер синхронизации недоступен: {e}")))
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
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                AppError::new("sync_unauthorized", "Сервер отклонил токен")
            }
            StatusCode::NOT_FOUND => AppError::new("sync_not_found", format!("Сервер: {message}")),
            StatusCode::PAYLOAD_TOO_LARGE => AppError::new("sync_too_large", format!("Сервер: {message}")),
            _ => AppError::new(
                "sync_server",
                format!("Ошибка сервера ({}{}): {message}", status.as_u16(), detail
                    .as_ref()
                    .map(|d| format!(" {}", d.code))
                    .unwrap_or_default()),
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

    async fn json<T: serde::de::DeserializeOwned>(response: reqwest::Response) -> AppResult<T> {
        response
            .json::<T>()
            .await
            .map_err(|e| AppError::new("sync_protocol", format!("Не удалось разобрать ответ сервера: {e}")))
    }

    pub async fn health(&self) -> AppResult<()> {
        let response = self.send(self.http.get(self.url("/v1/health"))).await?;
        Self::ok(response).await?;
        Ok(())
    }

    pub async fn create_vault(&self, data: Vec<u8>, name: &str) -> AppResult<RemoteVault> {
        let request = self
            .auth(self.http.post(self.url("/v1/vaults")))
            .header(HEADER_SHA256, sha256_hex(&data))
            .header(HEADER_NAME, utf8_percent_encode(name, NON_ALPHANUMERIC).to_string())
            .body(data);
        Self::json(Self::ok(self.send(request).await?).await?).await
    }

    pub async fn list_vaults(&self) -> AppResult<Vec<RemoteVault>> {
        let request = self.auth(self.http.get(self.url("/v1/vaults")));
        Self::json(Self::ok(self.send(request).await?).await?).await
    }

    pub async fn get_vault(&self, id: &str) -> AppResult<RemoteVault> {
        let request = self.auth(self.http.get(self.url(&format!("/v1/vaults/{id}"))));
        Self::json(Self::ok(self.send(request).await?).await?).await
    }

    pub async fn delete_vault(&self, id: &str) -> AppResult<()> {
        let request = self.auth(self.http.delete(self.url(&format!("/v1/vaults/{id}"))));
        Self::ok(self.send(request).await?).await?;
        Ok(())
    }

    /// Скачивает блоб и сверяет его с контрольной суммой из заголовка ответа.
    pub async fn download(&self, id: &str, revision: Option<i64>) -> AppResult<(i64, Vec<u8>)> {
        let mut request = self.auth(self.http.get(self.url(&format!("/v1/vaults/{id}/blob"))));
        if let Some(revision) = revision {
            request = request.query(&[("revision", revision)]);
        }
        let response = Self::ok(self.send(request).await?).await?;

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
        let condition = match if_match {
            IfMatch::Revision(revision) => revision.to_string(),
            IfMatch::Force => "*".to_string(),
        };
        let request = self
            .auth(self.http.put(self.url(&format!("/v1/vaults/{id}/blob"))))
            .header(HEADER_SHA256, sha256_hex(&data))
            .header("if-match", condition)
            .body(data);

        let response = self.send(request).await?;
        match response.status() {
            StatusCode::OK => Ok(PushOutcome::Created(Self::json(response).await?)),
            StatusCode::CONFLICT => {
                let body = response.text().await.unwrap_or_default();
                let current = serde_json::from_str::<ErrorBody>(&body)
                    .ok()
                    .and_then(|b| b.error.current_revision)
                    .ok_or_else(|| {
                        AppError::new("sync_protocol", "Сервер сообщил о конфликте без текущей ревизии")
                    })?;
                Ok(PushOutcome::Conflict {
                    current_revision: current,
                })
            }
            _ => Err(Self::error(response).await),
        }
    }

    pub async fn revisions(&self, id: &str) -> AppResult<Vec<RemoteRevision>> {
        let request = self.auth(self.http.get(self.url(&format!("/v1/vaults/{id}/revisions"))));
        Self::json(Self::ok(self.send(request).await?).await?).await
    }

    pub async fn restore(&self, id: &str, revision: i64) -> AppResult<RemoteVault> {
        let request = self.auth(
            self.http
                .post(self.url(&format!("/v1/vaults/{id}/revisions/{revision}/restore"))),
        );
        Self::json(Self::ok(self.send(request).await?).await?).await
    }
}
