//! API tokens (#20): the signed-in user makes, lists and revokes their own.
//! These routes take no tokens: a token can't make or revoke tokens.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use leafshutter_core::tokens::Scope;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::auth::tokens;

/// What a token may be used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum TokenScope {
    /// Read albums, photos and videos the user may see, and search.
    #[serde(rename = "albums:read")]
    AlbumsRead,
    /// Create, edit, move and trash albums, photos and videos the user may
    /// change, and share albums.
    #[serde(rename = "albums:write")]
    AlbumsWrite,
    /// Upload photos and videos into albums the user may add to.
    #[serde(rename = "media:upload")]
    MediaUpload,
    /// Download originals unchanged, with all their metadata, from the
    /// user's own albums (all albums for admins).
    #[serde(rename = "media:originals")]
    MediaOriginals,
}

impl From<TokenScope> for Scope {
    fn from(scope: TokenScope) -> Self {
        match scope {
            TokenScope::AlbumsRead => Self::AlbumsRead,
            TokenScope::AlbumsWrite => Self::AlbumsWrite,
            TokenScope::MediaUpload => Self::MediaUpload,
            TokenScope::MediaOriginals => Self::MediaOriginals,
        }
    }
}

impl From<Scope> for TokenScope {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::AlbumsRead => Self::AlbumsRead,
            Scope::AlbumsWrite => Self::AlbumsWrite,
            Scope::MediaUpload => Self::MediaUpload,
            Scope::MediaOriginals => Self::MediaOriginals,
        }
    }
}

/// One of the user's tokens. The token itself is shown only once, when it
/// is made.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApiToken {
    pub id: Uuid,
    pub name: String,
    /// The token's start, such as `lsh_Ab3x`, to tell tokens apart.
    pub hint: String,
    pub scopes: Vec<TokenScope>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Null: it doesn't expire.
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Null: never used.
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    /// It has expired and no longer works.
    pub expired: bool,
}

impl From<tokens::TokenRow> for ApiToken {
    fn from(row: tokens::TokenRow) -> Self {
        Self {
            expired: row
                .expires_at
                .is_some_and(|at| at <= OffsetDateTime::now_utc()),
            id: row.id,
            name: row.name,
            hint: row.hint,
            scopes: row.scopes.into_iter().map(Into::into).collect(),
            created_at: row.created_at,
            expires_at: row.expires_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// The signed-in user's API tokens, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/auth/tokens",
    tag = "auth",
    responses((status = OK, body = Vec<ApiToken>), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn list_tokens(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<ApiToken>>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let rows = tokens::list(&state.db, user.user_id).await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// A token to make.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NewApiToken {
    /// What it is for, such as "Upload script on the laptop".
    pub name: String,
    /// At least one.
    pub scopes: Vec<TokenScope>,
    /// When it stops working; null: never.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// A new token, with the token itself. It is shown only this once.
#[derive(Debug, Serialize, ToSchema)]
pub struct CreatedApiToken {
    #[serde(flatten)]
    pub entry: ApiToken,
    /// Send it as `Authorization: Bearer <token>`.
    pub token: String,
}

/// Makes an API token for the signed-in user. It acts for them, with their
/// role at the time of each request, limited to its scopes.
#[utoipa::path(
    post,
    path = "/api/v1/auth/tokens",
    tag = "auth",
    request_body = NewApiToken,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = CreatedApiToken),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn create_token(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewApiToken>,
) -> Result<(StatusCode, Json<CreatedApiToken>), ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::Invalid("name: use 1 to 100 characters".into()));
    }
    let mut scopes: Vec<Scope> = body.scopes.into_iter().map(Into::into).collect();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(ApiError::Invalid("scopes: choose at least one".into()));
    }
    if body
        .expires_at
        .is_some_and(|at| at <= OffsetDateTime::now_utc())
    {
        return Err(ApiError::Invalid(
            "expires_at: choose a time in the future".into(),
        ));
    }
    let made = tokens::create(&state.db, user.user_id, name, &scopes, body.expires_at).await?;
    tracing::info!(user = %user.user_id, token = %made.id, "API token created");
    let entry = tokens::list(&state.db, user.user_id)
        .await?
        .into_iter()
        .find(|t| t.id == made.id)
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("the new token is gone")))?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedApiToken {
            entry: entry.into(),
            token: made.token,
        }),
    ))
}

/// Revokes one of the signed-in user's tokens. It stops working at once.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/tokens/{id}",
    tag = "auth",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody),
    )
)]
pub async fn revoke_token(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    if !tokens::revoke(&state.db, user.user_id, id).await? {
        return Err(ApiError::NotFound);
    }
    tracing::info!(user = %user.user_id, token = %id, "API token revoked");
    Ok(StatusCode::NO_CONTENT)
}
