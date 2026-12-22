//! Единый формат ошибок API: `{"error": {"code": ..., "message": ...}}`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("Подтвердите почту и повторите вход")]
    VerificationRequired,
    #[error("{0}")]
    NotFound(String),
    /// Ревизия клиента устарела: в ответе передаётся текущая ревизия сервера.
    #[error("Ревизия устарела: на сервере ревизия {current_revision}")]
    Conflict { current_revision: i64 },
    /// Конфликт без ревизии: например, почта уже занята.
    #[error("{0}")]
    ConflictMessage(String),
    #[error("{0}")]
    PreconditionRequired(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    TooManyRequests(String),
    #[error("Внутренняя ошибка сервера")]
    Internal(String),
}

#[derive(Serialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Serialize)]
struct ErrorDetail {
    code: &'static str,
    message: String,
    #[serde(rename = "currentRevision", skip_serializing_if = "Option::is_none")]
    current_revision: Option<i64>,
}

impl ApiError {
    pub fn internal(error: impl std::fmt::Display) -> Self {
        // Подробности пишем в журнал, наружу отдаём только общее сообщение.
        tracing::error!(%error, "внутренняя ошибка");
        Self::Internal(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, current_revision) = match &self {
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request", None),
            Self::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized", None),
            Self::VerificationRequired => (StatusCode::FORBIDDEN, "verification_required", None),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden", None),
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", None),
            Self::Conflict { current_revision } => (StatusCode::CONFLICT, "conflict", Some(*current_revision)),
            Self::ConflictMessage(_) => (StatusCode::CONFLICT, "conflict", None),
            Self::PreconditionRequired(_) => (StatusCode::PRECONDITION_REQUIRED, "precondition_required", None),
            Self::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "too_large", None),
            Self::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests", None),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal", None),
        };

        let message = match &self {
            Self::Internal(_) => "Внутренняя ошибка сервера".to_string(),
            other => other.to_string(),
        };

        (
            status,
            Json(ErrorBody {
                error: ErrorDetail {
                    code,
                    message,
                    current_revision,
                },
            }),
        )
            .into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
