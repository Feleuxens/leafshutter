//! Calls every route that needs a signed-in user as each role and as an
//! anonymous visitor, and checks the answer.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::auth_tests::{Browser, PASSWORD, create_user};

/// Routes anyone may call. Everything else must be in [`PRIVATE_ROUTES`].
const PUBLIC_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/health"),
    ("GET", "/api/ready"),
    ("GET", "/api/v1/auth/session"),
    ("POST", "/api/v1/auth/sign-in"),
    // The pending sign-in's cookie decides; tested in second_factor_tests.rs.
    ("POST", "/api/v1/auth/sign-in/second-factor"),
    ("POST", "/api/v1/auth/sign-in/passkey/start"),
    ("POST", "/api/v1/auth/sign-in/passkey"),
    // Visibility rules decide; tested in album_tests.rs.
    ("GET", "/api/v1/albums"),
    ("GET", "/api/v1/albums/{id}"),
    // Same rules as the album; tested in album_media_tests.rs.
    ("GET", "/api/v1/albums/{id}/media"),
    // Same rules as the album; tested in photos/tests.rs.
    ("GET", "/api/v1/albums/{id}/media/{item}"),
    // The album's rules and download setting; tested in media/downloads/tests.rs.
    ("GET", "/api/v1/albums/{id}/media/{item}/downloads/{kind}"),
    // The album's rules and download setting; tested in archives/tests.rs.
    ("GET", "/api/v1/albums/{id}/archive"),
    ("POST", "/api/v1/albums/{id}/archive"),
    ("GET", "/api/v1/albums/{id}/archive/download"),
    // The album's rules decide; counting rules are tested in counts/tests.rs.
    ("POST", "/api/v1/albums/{id}/events"),
    // Only adds to a counter; tested in counts/tests.rs.
    ("POST", "/api/v1/events"),
    // The album's rules and its password decide; tested in password_tests.rs.
    ("POST", "/api/v1/albums/{id}/unlock"),
    // The album's rules and the bot check decide; tested in removal_tests.rs.
    ("POST", "/api/v1/removal-requests"),
    ("GET", "/api/v1/resolve"),
    // Same rules as the album it leads to; tested in old_link_tests.rs.
    ("GET", "/api/v1/old-links"),
    // Public albums only; tested in category_tests.rs.
    ("GET", "/api/v1/categories"),
    ("GET", "/api/v1/categories/{slug}"),
    ("GET", "/api/v1/categories/{slug}/media"),
    // The site's name, texts and links, for every page.
    ("GET", "/api/v1/site"),
    // Pages an admin wrote for everyone (#83); tested in page_tests.rs.
    ("GET", "/api/v1/pages/{slug}"),
    // The secret token in the link decides; tested in users/tests.rs.
    ("GET", "/api/v1/invites/{token}"),
    ("POST", "/api/v1/invites/{token}"),
    ("GET", "/api/v1/password-resets/{token}"),
    ("POST", "/api/v1/password-resets/{token}"),
    // Public albums decide; tested in profile/tests.rs.
    ("GET", "/api/v1/users/{username}"),
    // Public albums and the metadata policy decide; tested in tags/tests.rs.
    ("GET", "/api/v1/tags/{slug}"),
    ("GET", "/api/v1/tags/{slug}/media"),
    // Indexable albums only; tested in crawlers/tests.rs.
    ("GET", "/api/v1/sitemap"),
    // Public albums only, the same for everyone; tested in feeds/tests.rs.
    ("GET", "/api/v1/feeds/albums"),
    // The bot check, for visitors before anything else; tested in check/tests.rs.
    ("GET", "/api/v1/check"),
    ("POST", "/api/v1/check"),
    // The search scope decides who finds what; tested in search/tests.rs.
    ("GET", "/api/v1/search"),
    // "Forgot password": the same answer for everyone; tested in email/tests.rs.
    ("GET", "/api/v1/auth/forgot-password"),
    ("POST", "/api/v1/auth/forgot-password"),
];

use StatusCode as S;
const UNAUTHORIZED: S = S::UNAUTHORIZED;
const FORBIDDEN: S = S::FORBIDDEN;

/// A route, the path to call (with example parameters), the body, and the
/// expected status for: anonymous, viewer, editor, admin, owner.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    fn() -> Option<Value>,
    [S; 5],
);

fn viewer_invite() -> Option<Value> {
    Some(json!({ "role": "viewer" }))
}
fn merge_into() -> Option<Value> {
    Some(json!({ "into": "other" }))
}

fn empty_object() -> Option<Value> {
    Some(json!({}))
}

fn no_body() -> Option<Value> {
    None
}

fn no_checksums() -> Option<Value> {
    Some(json!({ "album": "none", "sha256": [] }))
}

fn empty_media_batch() -> Option<Value> {
    Some(json!({ "items": [], "changes": {} }))
}

fn default_poster() -> Option<Value> {
    Some(json!({ "time_ms": null }))
}

fn empty_names() -> Option<Value> {
    Some(json!({ "names": {} }))
}

fn no_categories() -> Option<Value> {
    Some(json!({ "slugs": [] }))
}

fn redirect_to_nowhere() -> Option<Value> {
    Some(json!({ "path": "/album/43n", "album": "AbCdEfGhIj" }))
}

fn empty_batch() -> Option<Value> {
    Some(json!({ "items": [] }))
}
fn same_password() -> Option<Value> {
    Some(json!({ "current_password": PASSWORD, "new_password": PASSWORD }))
}
fn unknown_admin() -> Option<Value> {
    Some(json!({ "username": "nobody" }))
}
fn new_album() -> Option<Value> {
    Some(json!({ "title": "Stadtlauf 2026" }))
}
fn album_changes() -> Option<Value> {
    Some(json!({ "title": "Renamed" }))
}
fn move_media() -> Option<Value> {
    Some(json!({ "items": ["AbCdEfGhIj"] }))
}
fn move_top() -> Option<Value> {
    Some(json!({ "parent": null }))
}
fn wrong_code() -> Option<Value> {
    Some(json!({ "code": "000000" }))
}
fn passkey_name() -> Option<Value> {
    Some(json!({ "name": "Security key" }))
}
fn no_credential() -> Option<Value> {
    Some(json!({ "credential": {} }))
}
fn wrong_password() -> Option<Value> {
    Some(json!({ "password": "not the password" }))
}
fn dismiss() -> Option<Value> {
    Some(json!({ "action": "dismiss" }))
}
fn no_password() -> Option<Value> {
    Some(json!({ "password": null }))
}
fn public_level() -> Option<Value> {
    Some(json!({ "visibility": "public" }))
}
fn regenerate_nothing() -> Option<Value> {
    Some(json!({ "scope": "photo", "id": "AbCdEfGhIj" }))
}
fn new_token() -> Option<Value> {
    Some(json!({ "name": "Script", "scopes": ["albums:read"] }))
}
fn viewer_share() -> Option<Value> {
    Some(json!({ "role": "viewer" }))
}
fn setting_value() -> Option<Value> {
    Some(json!({ "value": 30 }))
}

fn empty_titles() -> Option<Value> {
    Some(json!({ "titles": {} }))
}

fn new_description() -> Option<Value> {
    Some(json!({ "description": "New" }))
}

fn software_encoder() -> Option<Value> {
    Some(json!({ "encoder": "software" }))
}

const PRIVATE_ROUTES: &[Case] = &[
    // The user's own account: every role.
    (
        "POST /api/v1/auth/sign-out",
        "/api/v1/auth/sign-out",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    (
        "GET /api/v1/auth/sessions",
        "/api/v1/auth/sessions",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    // An unknown session: allowed, then not found.
    (
        "DELETE /api/v1/auth/sessions/{id}",
        "/api/v1/auth/sessions/019ae4a0-0000-7000-8000-00000000ffff",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/auth/sessions/end-others",
        "/api/v1/auth/sessions/end-others",
        "POST",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "PUT /api/v1/auth/password",
        "/api/v1/auth/password",
        "PUT",
        same_password,
        [
            UNAUTHORIZED,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    // Admin area: admins and the owner only.
    (
        "GET /api/v1/admin/overview",
        "/api/v1/admin/overview",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/counts",
        "/api/v1/admin/counts",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/server",
        "/api/v1/admin/server",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/updates",
        "/api/v1/admin/updates",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/encoder-tests",
        "/api/v1/admin/encoder-tests",
        "POST",
        software_encoder,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::ACCEPTED, S::ACCEPTED],
    ),
    (
        "GET /api/v1/admin/encoder-tests/{id}",
        "/api/v1/admin/encoder-tests/0195a1b2-0000-7000-8000-000000000000",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/email",
        "/api/v1/admin/email",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    // Allowed, then refused: no mail server is set up in the test.
    (
        "POST /api/v1/admin/email/test",
        "/api/v1/admin/email/test",
        "POST",
        empty_object,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::CONFLICT, S::CONFLICT],
    ),
    (
        "GET /api/v1/admin/jobs/failed",
        "/api/v1/admin/jobs/failed",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/jobs/{id}/retry",
        "/api/v1/admin/jobs/019ae4a0-0000-7000-8000-00000000ffff/retry",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/jobs/{id}",
        "/api/v1/admin/jobs/019ae4a0-0000-7000-8000-00000000ffff",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/branding",
        "/api/v1/admin/branding",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        // An empty body: admins get past the permission check to the file check.
        "PUT /api/v1/admin/branding/{kind}",
        "/api/v1/admin/branding/logo",
        "PUT",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "DELETE /api/v1/admin/branding/{kind}",
        "/api/v1/admin/branding/logo",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    (
        // No name: admins get past the permission check to the name check.
        "POST /api/v1/admin/fonts",
        "/api/v1/admin/fonts?name=",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "DELETE /api/v1/admin/fonts/{id}",
        "/api/v1/admin/fonts/0190d7a4-1f2b-7c3d-8e4f-5a6b7c8d9e0f",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/trash/restore",
        "/api/v1/admin/trash/restore",
        "POST",
        empty_batch,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/trash/delete",
        "/api/v1/admin/trash/delete",
        "POST",
        empty_batch,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/trash/empty",
        "/api/v1/admin/trash/empty",
        "POST",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/media/batch",
        "/api/v1/media/batch",
        "POST",
        empty_media_batch,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/settings",
        "/api/v1/admin/settings",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "PUT /api/v1/admin/settings/{key}",
        "/api/v1/admin/settings/sessions.lifetime_days",
        "PUT",
        setting_value,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    (
        "DELETE /api/v1/admin/settings/{key}",
        "/api/v1/admin/settings/sessions.lifetime_days",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    // Only the owner hands over ownership; "nobody" isn't an admin, so the
    // owner gets 422 here (the happy path is tested in owner.rs).
    (
        "POST /api/v1/admin/ownership",
        "/api/v1/admin/ownership",
        "POST",
        unknown_admin,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            FORBIDDEN,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    // Albums. Changing a specific album also depends on ownership and
    // visibility (album_tests.rs); an unknown album is 404 for everyone.
    (
        "POST /api/v1/albums",
        "/api/v1/albums",
        "POST",
        new_album,
        [UNAUTHORIZED, FORBIDDEN, S::CREATED, S::CREATED, S::CREATED],
    ),
    (
        "GET /api/v1/admin/albums",
        "/api/v1/admin/albums",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/albums/counts",
        "/api/v1/admin/albums/counts",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "PATCH /api/v1/albums/{id}",
        "/api/v1/albums/AbCdEfGhIj",
        "PATCH",
        album_changes,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/albums/{id}/media/order",
        "/api/v1/albums/AbCdEfGhIj/media/order",
        "POST",
        move_media,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/albums/{id}/move",
        "/api/v1/albums/AbCdEfGhIj/move",
        "POST",
        move_top,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/albums/{id}",
        "/api/v1/albums/AbCdEfGhIj",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/albums/{id}/restore",
        "/api/v1/albums/AbCdEfGhIj/restore",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PUT /api/v1/albums/{id}/visibility",
        "/api/v1/albums/AbCdEfGhIj/visibility",
        "PUT",
        public_level,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PUT /api/v1/albums/{id}/password",
        "/api/v1/albums/AbCdEfGhIj/password",
        "PUT",
        no_password,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/albums/{id}/link",
        "/api/v1/albums/AbCdEfGhIj/link",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/redirects",
        "/api/v1/admin/redirects",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/categories",
        "/api/v1/admin/categories",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/categories",
        "/api/v1/admin/categories",
        "POST",
        empty_names,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "PATCH /api/v1/admin/categories/{slug}",
        "/api/v1/admin/categories/none",
        "PATCH",
        empty_object,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/categories/{slug}",
        "/api/v1/admin/categories/none",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/pages",
        "/api/v1/admin/pages",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/pages",
        "/api/v1/admin/pages",
        "POST",
        empty_titles,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "PATCH /api/v1/admin/pages/{slug}",
        "/api/v1/admin/pages/nothing",
        "PATCH",
        empty_object,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/pages/{slug}",
        "/api/v1/admin/pages/nothing",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/tags",
        "/api/v1/admin/tags",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "PATCH /api/v1/admin/tags/{slug}",
        "/api/v1/admin/tags/no-such-tag",
        "PATCH",
        empty_object,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/tags/{slug}",
        "/api/v1/admin/tags/no-such-tag",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/tags/{slug}/merge",
        "/api/v1/admin/tags/no-such-tag/merge",
        "POST",
        merge_into,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PUT /api/v1/admin/categories/order",
        "/api/v1/admin/categories/order",
        "PUT",
        no_categories,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "GET /api/v1/admin/import",
        "/api/v1/admin/import",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/import/start",
        "/api/v1/admin/import/start",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/import/pause",
        "/api/v1/admin/import/pause",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/import/resume",
        "/api/v1/admin/import/resume",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/import/stop",
        "/api/v1/admin/import/stop",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // After the cases above: they find no import yet. The admin's check
    // starts one, so the owner's finds it running.
    (
        "POST /api/v1/admin/import/check",
        "/api/v1/admin/import/check",
        "POST",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::CONFLICT],
    ),
    (
        "POST /api/v1/admin/redirects",
        "/api/v1/admin/redirects",
        "POST",
        redirect_to_nowhere,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/redirects",
        "/api/v1/admin/redirects?path=/a/none",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/uploads/defaults",
        "/api/v1/uploads/defaults",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/uploads/duplicates",
        "/api/v1/uploads/duplicates",
        "POST",
        no_checksums,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    (
        "GET /api/v1/uploads/{id}",
        "/api/v1/uploads/AbCdEfGhIjKlMnOpQrStUv",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/media/{id}",
        "/api/v1/media/AbCdEfGhIj",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PATCH /api/v1/media/{id}",
        "/api/v1/media/AbCdEfGhIj",
        "PATCH",
        new_description,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // Album owners and admins only; tested in original_tests.rs.
    (
        "GET /api/v1/media/{id}/original",
        "/api/v1/media/AbCdEfGhIj/original",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PUT /api/v1/media/{id}/poster",
        "/api/v1/media/AbCdEfGhIj/poster",
        "PUT",
        default_poster,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/media/{id}/restore",
        "/api/v1/media/AbCdEfGhIj/restore",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/trash",
        "/api/v1/admin/trash",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    // An album's cameras (#34): those who manage its photos; nobody for an
    // album that doesn't exist.
    (
        "GET /api/v1/albums/{id}/cameras",
        "/api/v1/albums/AbCdEfGhIj/cameras",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // Photos without an album: editors see their own, admins everyone's.
    (
        "GET /api/v1/unfiled-media",
        "/api/v1/unfiled-media",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, S::OK, S::OK, S::OK],
    ),
    // The user's own API tokens: every role.
    (
        "GET /api/v1/auth/tokens",
        "/api/v1/auth/tokens",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/auth/tokens",
        "/api/v1/auth/tokens",
        "POST",
        new_token,
        [UNAUTHORIZED, S::CREATED, S::CREATED, S::CREATED, S::CREATED],
    ),
    (
        "DELETE /api/v1/auth/tokens/{id}",
        "/api/v1/auth/tokens/00000000-0000-7000-8000-000000000001",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // The user's own profile: every role.
    (
        "GET /api/v1/profile",
        "/api/v1/profile",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "PATCH /api/v1/profile",
        "/api/v1/profile",
        "PATCH",
        empty_object,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "PUT /api/v1/profile/avatar",
        "/api/v1/profile/avatar",
        "PUT",
        no_body,
        [
            UNAUTHORIZED,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "DELETE /api/v1/profile/avatar",
        "/api/v1/profile/avatar",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
            S::NO_CONTENT,
        ],
    ),
    // Data exports (#91): every role exports their own data.
    (
        "GET /api/v1/profile/exports",
        "/api/v1/profile/exports",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/profile/exports",
        "/api/v1/profile/exports",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::ACCEPTED,
            S::ACCEPTED,
            S::ACCEPTED,
            S::ACCEPTED,
        ],
    ),
    // Only the user and admins download an export; others learn nothing.
    (
        "GET /api/v1/exports/{id}/download",
        "/api/v1/exports/AbCdEfGhIj/download",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // An admin exports any user's data.
    (
        "GET /api/v1/admin/users/{id}/exports",
        "/api/v1/admin/users/00000000-0000-7000-8000-000000000001/exports",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/users/{id}/exports",
        "/api/v1/admin/users/00000000-0000-7000-8000-000000000001/exports",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // Regenerating derivatives (#44): admins and the owner.
    (
        "GET /api/v1/admin/regenerations",
        "/api/v1/admin/regenerations",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/regenerations",
        "/api/v1/admin/regenerations",
        "POST",
        regenerate_nothing,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // Counts (#102): those who may change the album, as for sharing.
    (
        "GET /api/v1/albums/{id}/counts",
        "/api/v1/albums/AbCdEfGhIj/counts",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // Sharing (#28): those who may change the album; nobody may change an
    // album that doesn't exist.
    (
        "GET /api/v1/albums/{id}/shares",
        "/api/v1/albums/AbCdEfGhIj/shares",
        "GET",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "PUT /api/v1/albums/{id}/shares/{username}",
        "/api/v1/albums/AbCdEfGhIj/shares/viewer",
        "PUT",
        viewer_share,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/albums/{id}/shares/{username}",
        "/api/v1/albums/AbCdEfGhIj/shares/viewer",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    // The user's own list: every role.
    (
        "GET /api/v1/shared-albums",
        "/api/v1/shared-albums",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    // Users and invites: admins and the owner.
    (
        "GET /api/v1/admin/users",
        "/api/v1/admin/users",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "PATCH /api/v1/admin/users/{id}",
        "/api/v1/admin/users/00000000-0000-7000-8000-000000000001",
        "PATCH",
        empty_object,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "POST /api/v1/admin/users/{id}/password-reset",
        "/api/v1/admin/users/00000000-0000-7000-8000-000000000001/password-reset",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "GET /api/v1/admin/invites",
        "/api/v1/admin/invites",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/invites",
        "/api/v1/admin/invites",
        "POST",
        viewer_invite,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::CREATED, S::CREATED],
    ),
    (
        "GET /api/v1/auth/second-factors",
        "/api/v1/auth/second-factors",
        "GET",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/auth/totp/start",
        "/api/v1/auth/totp/start",
        "POST",
        no_body,
        [UNAUTHORIZED, S::OK, S::OK, S::OK, S::OK],
    ),
    (
        "POST /api/v1/auth/totp",
        "/api/v1/auth/totp",
        "POST",
        wrong_code,
        [
            UNAUTHORIZED,
            UNAUTHORIZED,
            UNAUTHORIZED,
            UNAUTHORIZED,
            UNAUTHORIZED,
        ],
    ),
    (
        "DELETE /api/v1/auth/totp",
        "/api/v1/auth/totp",
        "DELETE",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, FORBIDDEN, FORBIDDEN],
    ),
    (
        "POST /api/v1/auth/passkeys/start",
        "/api/v1/auth/passkeys/start",
        "POST",
        passkey_name,
        [
            UNAUTHORIZED,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "POST /api/v1/auth/passkeys",
        "/api/v1/auth/passkeys",
        "POST",
        no_credential,
        [
            UNAUTHORIZED,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "DELETE /api/v1/auth/passkeys/{id}",
        "/api/v1/auth/passkeys/00000000-0000-7000-8000-000000000001",
        "DELETE",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, FORBIDDEN, FORBIDDEN],
    ),
    (
        "POST /api/v1/auth/recovery-codes",
        "/api/v1/auth/recovery-codes",
        "POST",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, FORBIDDEN, FORBIDDEN],
    ),
    (
        "POST /api/v1/auth/reauthenticate",
        "/api/v1/auth/reauthenticate",
        "POST",
        wrong_password,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, FORBIDDEN, FORBIDDEN],
    ),
    (
        "POST /api/v1/auth/reauthenticate/passkey/start",
        "/api/v1/auth/reauthenticate/passkey/start",
        "POST",
        no_body,
        [
            UNAUTHORIZED,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "POST /api/v1/auth/reauthenticate/passkey",
        "/api/v1/auth/reauthenticate/passkey",
        "POST",
        no_credential,
        [
            UNAUTHORIZED,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
            S::UNPROCESSABLE_ENTITY,
        ],
    ),
    (
        "GET /api/v1/admin/removal-requests",
        "/api/v1/admin/removal-requests",
        "GET",
        no_body,
        [UNAUTHORIZED, FORBIDDEN, FORBIDDEN, S::OK, S::OK],
    ),
    (
        "POST /api/v1/admin/removal-requests/{id}",
        "/api/v1/admin/removal-requests/00000000-0000-7000-8000-000000000001",
        "POST",
        dismiss,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
    (
        "DELETE /api/v1/admin/invites/{id}",
        "/api/v1/admin/invites/00000000-0000-7000-8000-000000000001",
        "DELETE",
        no_body,
        [
            UNAUTHORIZED,
            FORBIDDEN,
            FORBIDDEN,
            S::NOT_FOUND,
            S::NOT_FOUND,
        ],
    ),
];

const ROLES: [Option<&str>; 5] = [
    None,
    Some("viewer"),
    Some("editor"),
    Some("admin"),
    Some("owner"),
];

#[test]
fn every_route_is_covered() {
    let doc = super::openapi();
    let mut routes = BTreeSet::new();
    for (path, item) in &doc.paths.paths {
        let methods = [
            ("GET", item.get.is_some()),
            ("POST", item.post.is_some()),
            ("PUT", item.put.is_some()),
            ("PATCH", item.patch.is_some()),
            ("DELETE", item.delete.is_some()),
        ];
        for (method, present) in methods {
            if present {
                routes.insert(format!("{method} {path}"));
            }
        }
    }
    let covered: BTreeSet<String> = PUBLIC_ROUTES
        .iter()
        .map(|(m, p)| format!("{m} {p}"))
        .chain(PRIVATE_ROUTES.iter().map(|c| c.0.to_owned()))
        .collect();
    assert_eq!(
        routes, covered,
        "add new routes to PUBLIC_ROUTES or PRIVATE_ROUTES"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_private_route_answers_each_role_as_expected(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    for role in ROLES.iter().flatten() {
        create_user(&state, role, role).await;
    }

    let mut address = 0u32;
    for (route, path, method, body, expected) in PRIVATE_ROUTES {
        for (role, expected) in ROLES.iter().zip(expected) {
            // A fresh browser from its own address for every call, so earlier
            // calls (signing out, rate limits) can't influence this one.
            address += 1;
            let ip = format!(
                "10.{}.{}.{}:4000",
                address >> 16,
                (address >> 8) & 255,
                address & 255
            );
            let mut browser = Browser::from_address(state.clone(), &ip);
            if let Some(role) = role {
                let reply = browser.sign_in(role, PASSWORD).await;
                assert_eq!(reply.status, S::OK, "sign-in as {role}: {}", reply.body);
            }
            let csrf = browser.csrf().await;
            let method: Method = method.parse().unwrap();
            let reply = browser.send(method, path, body(), Some(&csrf)).await;
            assert_eq!(
                reply.status,
                *expected,
                "{route} as {}: {}",
                role.unwrap_or("anonymous"),
                reply.body
            );
        }
    }
}
