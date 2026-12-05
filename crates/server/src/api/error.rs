use std::collections::BTreeMap;
use std::time::Duration;

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

use crate::settings::SettingsError;

/// The body of every error response.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// A stable code for programs, such as `invalid_credentials`.
    pub error: String,
    /// A sentence for people, in English.
    pub message: String,
    /// The values in the message, such as a file name, for showing it in
    /// another language. Only for codes that have them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

/// A message for people with a stable code and the values in it, so the web
/// app can show it in the visitor's language. `message` is the English text.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize, ToSchema)]
pub struct Notice {
    /// A stable code, such as `duplicate_file`.
    #[serde(default)]
    pub code: String,
    #[serde(alias = "reason")]
    pub message: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

impl Notice {
    pub fn new(code: &str, message: impl Into<String>, params: &[(&str, &str)]) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("sign in first")]
    Unauthorized,
    /// Same answer for an unknown user and a wrong password.
    #[error("the username, email or password is wrong")]
    InvalidCredentials,
    #[error("the request is missing a valid CSRF token; reload the page and try again")]
    Csrf,
    #[error("you are not allowed to do this")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("this album needs a password")]
    PasswordRequired,
    #[error("too many attempts; try again later")]
    TooManyRequests { retry_after: Duration },
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    TooLarge(String),
    /// A refusal people see as written, with its own code and values.
    #[error("{}", .0.message)]
    Refused(Notice),
    #[error("something went wrong on the server")]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    fn parts(&self) -> (StatusCode, &str) {
        match self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            Self::Csrf => (StatusCode::FORBIDDEN, "csrf"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::PasswordRequired => (StatusCode::UNAUTHORIZED, "password_required"),
            Self::TooManyRequests { .. } => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            Self::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            Self::Refused(notice) => (StatusCode::UNPROCESSABLE_ENTITY, &notice.code),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl From<leafshutter_core::permissions::Decision> for ApiError {
    /// Only for decisions that deny; `Allow` is a bug in the caller.
    fn from(decision: leafshutter_core::permissions::Decision) -> Self {
        use leafshutter_core::permissions::Decision;
        match decision {
            Decision::SignIn => Self::Unauthorized,
            Decision::Forbidden => Self::Forbidden,
            Decision::NotFound => Self::NotFound,
            Decision::Allow => {
                Self::Internal(anyhow::anyhow!("an allowed action was treated as denied"))
            }
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<SettingsError> for ApiError {
    fn from(error: SettingsError) -> Self {
        match error {
            SettingsError::Unknown(_) => Self::NotFound,
            SettingsError::Invalid { .. } => Self::Invalid(error.to_string()),
            other => Self::Internal(other.into()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::Internal(error) = &self {
            tracing::error!("{error:#}");
        }
        let (status, code) = self.parts();
        let body = ErrorBody {
            error: code.to_owned(),
            message: self.to_string(),
            params: match &self {
                Self::Refused(notice) => notice.params.clone(),
                _ => BTreeMap::new(),
            },
        };
        let mut response = (status, Json(body)).into_response();
        if let Self::TooManyRequests { retry_after } = self {
            let seconds = retry_after.as_secs().max(1).to_string();
            if let Ok(value) = HeaderValue::from_str(&seconds) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}
