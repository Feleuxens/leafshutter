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
    /// With `check_required`: what a link preview of the page shows, so the
    /// check page can carry the same preview. With `password_required`: the
    /// album's title only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<CheckPreview>,
}

/// The link preview of a page behind the bot check.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CheckPreview {
    pub title: String,
    pub description: String,
    /// The preview image, which needs no check.
    pub image: Option<crate::media::images::ImageSource>,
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
    /// With the album's title for the password page's link preview, except
    /// for private albums, which have no link previews.
    #[error("this album needs a password")]
    PasswordRequired(Option<Box<CheckPreview>>),
    #[error("the password is wrong")]
    WrongPassword,
    /// A wrong code, recovery code or passkey in the second step of signing
    /// in, or while adding a second factor.
    #[error("the code is wrong or was used before")]
    WrongCode,
    /// Removing a second factor needs the password or a passkey first.
    #[error("confirm your password or a passkey first")]
    ReauthenticationRequired,
    /// The bot check comes first (#93).
    #[error("solve the browser check first")]
    CheckRequired(Option<Box<CheckPreview>>),
    /// Maintenance mode is on and the request comes from a visitor (#106).
    #[error("the site is down for maintenance; try again later")]
    Maintenance,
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
    /// An API token without a scope the route accepts (empty: the route
    /// takes no tokens).
    #[error("{}", token_scope_message(.0))]
    TokenScope(Vec<leafshutter_core::tokens::Scope>),
    #[error("something went wrong on the server")]
    Internal(#[from] anyhow::Error),
}

fn token_scope_message(accepted: &[leafshutter_core::tokens::Scope]) -> String {
    if accepted.is_empty() {
        "this route doesn't accept API tokens; sign in instead".to_owned()
    } else {
        let names: Vec<&str> = accepted.iter().map(|s| s.as_str()).collect();
        format!("the API token needs the scope {}", names.join(" or "))
    }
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
            Self::PasswordRequired(_) => (StatusCode::UNAUTHORIZED, "password_required"),
            Self::WrongPassword => (StatusCode::FORBIDDEN, "wrong_password"),
            Self::WrongCode => (StatusCode::UNAUTHORIZED, "wrong_code"),
            Self::ReauthenticationRequired => (StatusCode::FORBIDDEN, "reauthentication_required"),
            Self::CheckRequired(_) => (StatusCode::FORBIDDEN, "check_required"),
            Self::TooManyRequests { .. } => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            Self::Maintenance => (StatusCode::SERVICE_UNAVAILABLE, "maintenance"),
            Self::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            Self::Refused(notice) => (StatusCode::UNPROCESSABLE_ENTITY, &notice.code),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::TokenScope(_) => (StatusCode::FORBIDDEN, "insufficient_scope"),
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
                Self::TokenScope(accepted) => BTreeMap::from([(
                    "scopes".to_owned(),
                    accepted
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                )]),
                _ => BTreeMap::new(),
            },
            preview: match &self {
                Self::CheckRequired(preview) | Self::PasswordRequired(preview) => {
                    preview.as_deref().cloned()
                }
                _ => None,
            },
        };
        let mut response = (status, Json(body)).into_response();
        let retry_after = match self {
            Self::TooManyRequests { retry_after } => Some(retry_after),
            Self::Maintenance => Some(Duration::from_secs(crate::maintenance::RETRY_AFTER_SECONDS)),
            _ => None,
        };
        if let Some(retry_after) = retry_after {
            let seconds = retry_after.as_secs().max(1).to_string();
            if let Ok(value) = HeaderValue::from_str(&seconds) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}
