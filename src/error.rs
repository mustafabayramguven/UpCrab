use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{message}")]
    BadRequest {
        message: String,
        hint: Option<String>,
    },

    #[error("{message}")]
    Unauthorized { message: String },

    #[error("{message}")]
    NotFound { message: String },

    #[error("{message}")]
    Upstream {
        message: String,
        hint: Option<String>,
    },

    #[error("{message}")]
    RateLimited {
        message: String,
        hint: Option<String>,
    },

    #[error("{message}")]
    ProviderConfig {
        message: String,
        hint: Option<String>,
    },

    #[error("{0}")]
    Internal(String),
}

impl AppError {
    pub fn bad_request(message: impl Into<String>, hint: Option<String>) -> Self {
        Self::BadRequest {
            message: message.into(),
            hint,
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::Unauthorized {
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound {
            message: message.into(),
        }
    }

    pub fn upstream(message: impl Into<String>, hint: Option<String>) -> Self {
        Self::Upstream {
            message: message.into(),
            hint,
        }
    }

    pub fn rate_limited(message: impl Into<String>, hint: Option<String>) -> Self {
        Self::RateLimited {
            message: message.into(),
            hint,
        }
    }

    pub fn provider_config(message: impl Into<String>, hint: Option<String>) -> Self {
        Self::ProviderConfig {
            message: message.into(),
            hint,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }
}

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message, hint) = match self {
            AppError::BadRequest { message, hint } => {
                (StatusCode::BAD_REQUEST, "BAD_REQUEST", message, hint)
            }
            AppError::Unauthorized { message } => (
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                message,
                Some("Oturum açın veya X-API-Key / Authorization: Bearer başlığı gönderin.".to_string()),
            ),
            AppError::NotFound { message } => (StatusCode::NOT_FOUND, "NOT_FOUND", message, None),
            AppError::Upstream { message, hint } => {
                (StatusCode::BAD_GATEWAY, "UPSTREAM_ERROR", message, hint)
            }
            AppError::RateLimited { message, hint } => {
                (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED", message, hint)
            }
            AppError::ProviderConfig { message, hint } => (
                StatusCode::PRECONDITION_FAILED,
                "PROVIDER_CONFIG",
                message,
                hint,
            ),
            AppError::Internal(msg) => {
                tracing::error!(error = %msg, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    "Sunucu tarafında beklenmeyen bir hata oluştu.".to_string(),
                    Some(msg),
                )
            }
        };

        let body = ErrorEnvelope {
            error: ErrorBody {
                code,
                message,
                hint,
            },
        };
        (status, Json(body)).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
