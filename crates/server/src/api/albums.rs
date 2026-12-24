//! Albums: create, read, edit, list and order.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::ids::{Secret, ShortId};
use leafshutter_core::permissions::{
    AlbumAction, AlbumFacts, Decision, InstanceAction, ShareRole, check_album, effective_share,
    viewer,
};
use leafshutter_core::visibility::{
    AlbumAccess, ChildAlbum, Effective, OpenDecision, OpenRequest, Visibility, can_open,
    is_listed_child,
};
use serde::{Deserialize, Deserializer, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use super::metadata::{MetadataFieldName, visible_capture};
use crate::albums::order::{OrderError, Position};
use crate::albums::{self, AlbumRow, PathRow, Stats};
use crate::auth::{ClientIp, CurrentUser, MaybeUser, SessionUser};
use crate::unlocks::Visit;
use leafshutter_core::metadata::{MetadataField, MetadataPolicy};

const DATE_FORMAT: &[time::format_description::FormatItem<'static>] =
    time::macros::format_description!("[year]-[month]-[day]");

/// How an album sorts its photos and videos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    CaptureAsc,
    CaptureDesc,
    Manual,
}

impl SortOrder {
    fn as_str(self) -> &'static str {
        match self {
            Self::CaptureAsc => "capture_asc",
            Self::CaptureDesc => "capture_desc",
            Self::Manual => "manual",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "capture_desc" => Self::CaptureDesc,
            "manual" => Self::Manual,
            _ => Self::CaptureAsc,
        }
    }
}

/// What visitors may download from an album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DownloadSetting {
    /// Nothing.
    Off,
    /// The web size of photos (the largest derivative) and videos (1080p).
    Web,
    /// Full resolution too: originals without the metadata the album hides,
    /// and full-size JPEGs of HEIC photos.
    Full,
}

impl DownloadSetting {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Web => "web",
            Self::Full => "full",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "web" => Self::Web,
            "full" => Self::Full,
            _ => Self::Off,
        }
    }
}

/// An album's visibility level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VisibilityLevel {
    /// Everyone sees it; it appears in lists.
    Public,
    /// Opens only with its secret link; never listed.
    Unlisted,
    /// The owner, admins and users it is shared with.
    Private,
}

impl From<Visibility> for VisibilityLevel {
    fn from(v: Visibility) -> Self {
        match v {
            Visibility::Public => Self::Public,
            Visibility::Unlisted => Self::Unlisted,
            Visibility::Private => Self::Private,
        }
    }
}

impl From<VisibilityLevel> for Visibility {
    fn from(v: VisibilityLevel) -> Self {
        match v {
            VisibilityLevel::Public => Self::Public,
            VisibilityLevel::Unlisted => Self::Unlisted,
            VisibilityLevel::Private => Self::Private,
        }
    }
}

/// What a user an album is shared with may do there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ShareRoleName {
    /// Sees the album, its photos and videos.
    Viewer,
    /// Also uploads, edits, moves and removes photos and videos.
    Editor,
}

impl From<ShareRole> for ShareRoleName {
    fn from(role: ShareRole) -> Self {
        match role {
            ShareRole::Viewer => Self::Viewer,
            ShareRole::Editor => Self::Editor,
        }
    }
}

impl From<ShareRoleName> for ShareRole {
    fn from(role: ShareRoleName) -> Self {
        match role {
            ShareRoleName::Viewer => Self::Viewer,
            ShareRoleName::Editor => Self::Editor,
        }
    }
}

/// An album as visitors and the admin area see it.
#[derive(Debug, Serialize, ToSchema)]
pub struct Album {
    /// Short ID used in API paths.
    pub id: String,
    /// Used in page URLs: `/a/{slug}`.
    pub slug: String,
    pub title: String,
    pub description: String,
    /// Username of the album's owner.
    pub owner: String,
    /// The owner's display name, shown as the album's photographer.
    pub owner_name: String,
    /// The owner has a public profile at `/u/{owner}` to link to.
    pub owner_profile: bool,
    /// `YYYY-MM-DD`.
    pub event_date: Option<String>,
    /// IANA time zone for capture times without an offset; null for the site default.
    pub time_zone: Option<String>,
    /// How it sorts its photos: its own choice, else the site's default.
    pub sort_order: SortOrder,
    /// The album's own sort order; null: the site's default. Only for those
    /// who may change the album.
    pub sort_order_own: Option<SortOrder>,
    pub photo_count: i64,
    pub video_count: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub first_capture: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_capture: Option<OffsetDateTime>,
    /// Short ID of the cover photo: the chosen one, or the first in sort order.
    pub cover: Option<String>,
    /// The cover's derivatives, once it is processed.
    pub cover_image: Option<crate::media::images::Image>,
    /// Short ID of the parent album; null at the top level.
    pub parent: Option<String>,
    /// The signed-in user may change this album: its settings, visibility,
    /// sharing, photos and videos.
    pub can_edit: bool,
    /// The signed-in user may upload and edit photos and videos: those who
    /// may change the album, and users it is shared with as editors.
    pub can_manage_media: bool,
    /// How the album is shared with the signed-in user, when it is shared
    /// with them (directly or through an album it is in).
    pub shared_as: Option<ShareRoleName>,
    /// The album's own level, before its ancestors are taken into account.
    /// Only for those who may change the album.
    pub visibility: Option<VisibilityLevel>,
    /// The level that applies, the strictest along the album path. Only for
    /// those who may change the album.
    pub effective: Option<VisibilityLevel>,
    /// Slug of the category its photos have unless set otherwise.
    pub default_category: Option<String>,
    /// Which metadata the album shows. Only for those who may change the album.
    pub metadata: Option<AlbumMetadata>,
    /// The album's own choice for search engines; null: the site's
    /// default. Only for those who may change the album.
    pub search_engines: Option<bool>,
    /// What visitors may download: the album's own choice, else the site's
    /// default.
    pub downloads: DownloadSetting,
    /// The album's own download setting; null: the site's default. Only for
    /// those who may change the album.
    pub downloads_own: Option<DownloadSetting>,
    /// Whether the album's archive includes its videos: its own choice, else
    /// the site's default.
    pub archive_videos: bool,
    /// The album's own choice for videos in archives; null: the site's
    /// default. Only for those who may change the album.
    pub archive_videos_own: Option<bool>,
    /// The album's own choices for which counts visitors see; each null
    /// follows the site's default. Only for those who may change the album.
    pub show_counts: Option<ShowCounts>,
    /// The call-to-action button, when both its label and address are set.
    pub button: Option<AlbumButton>,
    /// The button's label as entered, also when the address is missing.
    /// Only for those who may change the album.
    pub button_label: Option<String>,
    /// The button's address as entered. Only for those who may change the
    /// album.
    pub button_url: Option<String>,
    /// The album has a password of its own. Only for those who may change
    /// the album.
    pub has_password: Option<bool>,
    /// A password on the album or an album it is in applies. Only for those
    /// who may change the album.
    pub locked: Option<bool>,
    /// The title for search results and link previews; null: the title.
    pub seo_title: Option<String>,
    /// The description for search results and link previews; null: the
    /// description.
    pub seo_description: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// An album's call-to-action button: a link to another website, opened in a
/// new tab.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AlbumButton {
    pub label: String,
    /// An `https://` or `http://` address.
    pub url: String,
}

/// Whether visitors see each counter: an album's own choices (null: the
/// site's default).
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct ShowCounts {
    pub views: Option<bool>,
    pub downloads: Option<bool>,
    pub shares: Option<bool>,
}

/// The site's choices for which counters visitors see.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct ShowCountsDefault {
    pub views: bool,
    pub downloads: bool,
    pub shares: bool,
}

/// The metadata an album shows, for those who may change it.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumMetadata {
    /// The album's own choice; null: the same as `inherited`.
    pub own: Option<Vec<MetadataFieldName>>,
    /// What the album shows without its own choice: its parent's, or the
    /// site's default.
    pub inherited: Vec<MetadataFieldName>,
}

/// An album for the response. `site_metadata` is the site's default list:
/// visitors see the album's date range only as far as its metadata policy
/// shows capture dates and times; those who may change it see all.
pub(super) fn album_response(
    row: &AlbumRow,
    stats: Option<&Stats>,
    can_edit: bool,
    site_metadata: &MetadataPolicy,
) -> Album {
    let stats = stats.cloned().unwrap_or_default();
    let policy = row.metadata_policy(site_metadata);
    let capture = |at: Option<OffsetDateTime>| {
        if can_edit {
            at
        } else {
            visible_capture(at, &policy)
        }
    };
    Album {
        id: row.short_id.clone(),
        slug: row.slug.clone(),
        title: row.title.clone(),
        description: row.description.clone(),
        owner: row.owner_username.clone(),
        owner_name: row.owner_name.clone(),
        owner_profile: row.owner_has_profile,
        event_date: row.event_date.and_then(|d| d.format(DATE_FORMAT).ok()),
        time_zone: row.time_zone.clone(),
        sort_order: SortOrder::parse(&row.sort_order),
        sort_order_own: row
            .sort_order_own
            .as_deref()
            .filter(|_| can_edit)
            .map(SortOrder::parse),
        photo_count: stats.photo_count,
        video_count: stats.video_count,
        first_capture: capture(stats.first_capture),
        last_capture: capture(stats.last_capture),
        cover: stats.cover,
        cover_image: stats.cover_image,
        parent: row.parent_short_id.clone(),
        can_edit,
        can_manage_media: can_edit,
        shared_as: None,
        visibility: can_edit.then(|| albums::parse_visibility(&row.visibility).into()),
        effective: can_edit.then(|| albums::parse_visibility(&row.effective_visibility).into()),
        default_category: row.default_category.clone(),
        search_engines: row.search_engines.filter(|_| can_edit),
        downloads: DownloadSetting::parse(&row.downloads),
        downloads_own: row
            .downloads_own
            .as_deref()
            .filter(|_| can_edit)
            .map(DownloadSetting::parse),
        archive_videos: row.archive_videos,
        archive_videos_own: row.archive_videos_own.filter(|_| can_edit),
        show_counts: can_edit.then_some(ShowCounts {
            views: row.show_views,
            downloads: row.show_downloads,
            shares: row.show_shares,
        }),
        metadata: can_edit.then(|| AlbumMetadata {
            own: row
                .metadata_shown
                .as_ref()
                .map(|sqlx::types::Json(p)| super::metadata::names(p)),
            inherited: super::metadata::names(&row.inherited_metadata_policy(site_metadata)),
        }),
        button: (!row.button_label.is_empty() && !row.button_url.is_empty()).then(|| AlbumButton {
            label: row.button_label.clone(),
            url: row.button_url.clone(),
        }),
        button_label: can_edit.then(|| row.button_label.clone()),
        button_url: can_edit.then(|| row.button_url.clone()),
        has_password: can_edit.then_some(row.has_password),
        locked: can_edit.then_some(row.effective_locked),
        seo_title: Some(row.seo_title.clone()).filter(|t| !t.is_empty()),
        seo_description: Some(row.seo_description.clone()).filter(|t| !t.is_empty()),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// An album the request may see, with what the rules decided about it.
pub(crate) struct Opened {
    pub row: AlbumRow,
    pub path: Vec<PathRow>,
    pub effective: Effective<Uuid>,
    pub can_edit: bool,
    /// May upload and edit photos and videos: those who may edit the album,
    /// and users it is shared with as editors.
    pub can_manage_media: bool,
    /// The share that applies to the signed-in user, if any.
    pub share: Option<ShareRole>,
}

pub(crate) fn facts<'a>(
    row: &AlbumRow,
    effective: &'a Effective<Uuid>,
    share: Option<ShareRole>,
) -> AlbumFacts<'a, Uuid, Uuid> {
    AlbumFacts {
        effective,
        owner: row.owner_id,
        share,
    }
}

/// The share that applies to the user on `path` (the album first). Admins
/// and the album's owner need none, so it costs no query for them.
async fn share_on_path(
    state: &AppState,
    user: Option<&SessionUser>,
    path: &[PathRow],
) -> Result<Option<ShareRole>, ApiError> {
    let Some(user) = user else { return Ok(None) };
    if user.actor()?.role.is_admin() || path.first().is_some_and(|a| a.owner_id == user.user_id) {
        return Ok(None);
    }
    let ids: Vec<Uuid> = path.iter().map(|p| p.id).collect();
    Ok(crate::shares::on_path(&state.db, user.user_id, &ids).await?)
}

async fn load(
    state: &AppState,
    short_id: &str,
) -> Result<(AlbumRow, Vec<PathRow>, Effective<Uuid>), ApiError> {
    ShortId::parse(short_id).map_err(|_| ApiError::NotFound)?;
    let row = albums::by_short_id(&state.db, short_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let path = albums::path(&state.db, row.id).await?;
    // An album in the trash, or inside one, exists only in the trash view.
    if path.iter().any(|p| p.trashed) {
        return Err(ApiError::NotFound);
    }
    let effective = albums::effective_on_path(&path)
        .remove(&row.id)
        .expect("the album is on its own path");
    Ok((row, path, effective))
}

/// Loads an album for reading: 404 unless the visitor may open it, and
/// `password_required` while a password on its path isn't unlocked in the
/// visitor's session.
pub(super) async fn open_album(
    state: &AppState,
    user: Option<&SessionUser>,
    visit: &Visit,
    short_id: &str,
    secret: Option<&str>,
) -> Result<Opened, ApiError> {
    open_album_with(state, user, visit, short_id, secret, true).await
}

/// Like [`open_album`], but `check_passwords: false` lets an album behind a
/// password through, for finding the album behind a URL: its page then asks
/// for the password.
async fn open_album_with(
    state: &AppState,
    user: Option<&SessionUser>,
    visit: &Visit,
    short_id: &str,
    secret: Option<&str>,
    check_passwords: bool,
) -> Result<Opened, ApiError> {
    let (row, path, effective) = load(state, short_id).await?;
    let actor = user.map(SessionUser::actor).transpose()?;
    let share = share_on_path(state, user, &path).await?;
    let presented = secret.and_then(|s| Secret::parse(s).ok());
    let required = albums::required_secret(&path, &effective);
    let access = AlbumAccess {
        effective: &effective,
        owner: row.owner_id,
        shared_with_viewer: share.is_some(),
    };
    let viewer = viewer(actor.as_ref());
    let decide = |unlocked: &[Uuid]| {
        let request = OpenRequest {
            presented_secret: presented.as_ref(),
            required_secret: required.as_ref(),
            unlocked_passwords: unlocked,
        };
        can_open(&access, &viewer, &request)
    };
    let mut decision = decide(&[]);
    if matches!(decision, OpenDecision::NeedsPassword(_)) && visit.0.is_some() {
        // Only now are the visitor's unlocks worth a query.
        let unlocked = crate::unlocks::unlocked(&state.db, visit, &effective.passwords).await?;
        decision = decide(&unlocked);
    }
    match decision {
        OpenDecision::Granted => {}
        OpenDecision::NeedsPassword(_) if !check_passwords => {}
        OpenDecision::NeedsPassword(_) => {
            // The password page's link preview names the album, nothing more.
            let preview = (effective.visibility != Visibility::Private).then(|| {
                Box::new(super::error::CheckPreview {
                    title: row.preview_title().to_owned(),
                    description: String::new(),
                    image: None,
                })
            });
            return Err(ApiError::PasswordRequired(preview));
        }
        OpenDecision::NotFound => return Err(ApiError::NotFound),
    }
    let facts = facts(&row, &effective, share);
    let can_edit = check_album(actor.as_ref(), AlbumAction::Edit, &facts) == Decision::Allow;
    let can_manage_media =
        check_album(actor.as_ref(), AlbumAction::ManageMedia, &facts) == Decision::Allow;
    Ok(Opened {
        row,
        path,
        effective,
        can_edit,
        can_manage_media,
        share,
    })
}

/// Whether search engines may index the album's page.
pub(crate) async fn indexable(state: &AppState, row: &AlbumRow) -> Result<bool, ApiError> {
    Ok(crate::crawlers::indexable(
        row.effective_visibility == "public",
        row.effective_locked,
        row.search_engines,
        state
            .settings
            .get(&crate::settings::SEARCH_ENGINES_DEFAULT)
            .await?,
        !crate::crawlers::enabled(&state.settings).await?.is_empty(),
    ))
}

/// The bot check for an album the visitor may open: passes, or answers
/// `check_required` with the album's link preview (none for private albums,
/// which have no link previews).
pub(super) async fn require_check(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    user: Option<&SessionUser>,
    ip: std::net::IpAddr,
    opened: &Opened,
) -> Result<(), ApiError> {
    if crate::check::passed_as(state, headers, user.is_some()).await? {
        return Ok(());
    }
    // Verified search engine crawlers, on albums they may index.
    if indexable(state, &opened.row).await?
        && let Some(engine) = state
            .crawlers
            .verified(&state.db, &state.settings, ip)
            .await?
    {
        tracing::debug!(
            engine = engine.as_str(),
            album = opened.row.short_id,
            "crawler"
        );
        return Ok(());
    }
    state
        .counters
        .record_check_asked(ip, crate::counters::user_agent(headers));
    let preview = if opened.effective.visibility == Visibility::Private {
        None
    } else {
        let stats = albums::stats(&state.db, &[opened.row.id], state.hdr_delivery().await?).await?;
        Some(Box::new(super::error::CheckPreview {
            title: opened.row.preview_title().to_owned(),
            description: opened.row.preview_description().to_owned(),
            image: stats
                .get(&opened.row.id)
                .and_then(|s| s.cover_image.as_ref())
                .and_then(|i| i.preview.clone()),
        }))
    };
    Err(ApiError::CheckRequired(preview))
}

/// Loads an album for a change: 404 unless the user may know it exists, 403
/// unless they may make the change.
pub(crate) async fn album_for(
    state: &AppState,
    user: &SessionUser,
    short_id: &str,
    action: AlbumAction,
) -> Result<Opened, ApiError> {
    let (row, path, effective) = load(state, short_id).await?;
    let actor = user.actor()?;
    let share = share_on_path(state, Some(user), &path).await?;
    let facts = facts(&row, &effective, share);
    match check_album(Some(&actor), action, &facts) {
        Decision::Allow => Ok(Opened {
            can_edit: check_album(Some(&actor), AlbumAction::Edit, &facts) == Decision::Allow,
            can_manage_media: check_album(Some(&actor), AlbumAction::ManageMedia, &facts)
                == Decision::Allow,
            row,
            path,
            effective,
            share,
        }),
        denied => Err(denied.into()),
    }
}

async fn respond(state: &AppState, row: &AlbumRow, can_edit: bool) -> Result<Album, ApiError> {
    let stats = albums::stats(&state.db, &[row.id], state.hdr_delivery().await?).await?;
    let site_metadata = state.metadata_default().await?;
    Ok(album_response(
        row,
        stats.get(&row.id),
        can_edit,
        &site_metadata,
    ))
}

fn check_title(title: &str) -> Result<String, ApiError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(ApiError::Invalid("title: use 1 to 200 characters".into()));
    }
    Ok(title.to_owned())
}

const MAX_BUTTON_LABEL: usize = 60;
const MAX_BUTTON_URL: usize = 2000;
const MAX_SEO_TITLE: usize = 200;
const MAX_SEO_DESCRIPTION: usize = 500;

/// A one-line text of at most `max` characters, trimmed.
fn check_text(field: &str, value: &str, max: usize) -> Result<String, ApiError> {
    let value = value.trim();
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(ApiError::Invalid(format!(
            "{field}: at most {max} characters on one line"
        )));
    }
    Ok(value.to_owned())
}

/// The button's address: empty, or an `https://` or `http://` address.
fn check_button_url(value: &str) -> Result<String, ApiError> {
    if value.trim().is_empty() {
        return Ok(String::new());
    }
    leafshutter_core::links::web_address(value, MAX_BUTTON_URL)
        .map(str::to_owned)
        .ok_or_else(|| {
            ApiError::Invalid("button_url: use a full address that starts with https://".into())
        })
}

fn check_description(description: &str) -> Result<(), ApiError> {
    if description.chars().count() > 10_000 {
        return Err(ApiError::Invalid(
            "description: use at most 10,000 characters".into(),
        ));
    }
    Ok(())
}

/// Checks a slug someone typed in: valid, and not used by another album or
/// by a redirect to another album.
async fn check_new_slug(state: &AppState, slug: &str, album: Uuid) -> Result<String, ApiError> {
    let slug = leafshutter_core::slug::Slug::parse(slug)
        .map_err(|e| ApiError::Invalid(format!("slug: {e}")))?;
    if albums::by_slug(&state.db, slug.as_str()).await?.is_some() {
        return Err(ApiError::Conflict(
            "slug: another album uses this slug".into(),
        ));
    }
    let redirect = crate::redirects::album_for_slug(&state.db, slug.as_str()).await?;
    if redirect.is_some_and(|target| target != album) {
        return Err(ApiError::Conflict(
            "slug: an old link to another album uses this slug; delete that redirect first".into(),
        ));
    }
    Ok(slug.as_str().to_owned())
}

fn parse_date(value: &str) -> Result<Date, ApiError> {
    Date::parse(value, DATE_FORMAT)
        .map_err(|_| ApiError::Invalid("event_date: use the format YYYY-MM-DD".into()))
}

async fn check_time_zone(_state: &AppState, zone: &str) -> Result<(), ApiError> {
    if leafshutter_core::capture::is_time_zone(zone) {
        Ok(())
    } else {
        Err(ApiError::Invalid(format!(
            "time_zone: {zone:?} is not a time zone name like Europe/Berlin"
        )))
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewAlbum {
    pub title: String,
    /// Short ID of the parent album; none for a top-level album. Needs
    /// permission to change the parent.
    pub parent: Option<String>,
    #[serde(default)]
    pub description: String,
    pub time_zone: Option<String>,
    pub sort_order: Option<SortOrder>,
    /// `YYYY-MM-DD`.
    pub event_date: Option<String>,
    /// The album's own level. Without it, the album is private. An unlisted
    /// album gets its secret link at once.
    pub visibility: Option<VisibilityLevel>,
    /// Slug of the category its photos get unless set otherwise.
    pub default_category: Option<String>,
}

/// Creates an album. New albums are private unless the request names another
/// level.
#[utoipa::path(
    post,
    path = "/api/v1/albums",
    tag = "albums",
    request_body = NewAlbum,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = Album),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn create_album(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewAlbum>,
) -> Result<(StatusCode, Json<Album>), ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let title = check_title(&body.title)?;
    check_description(&body.description)?;
    if let Some(zone) = &body.time_zone {
        check_time_zone(&state, zone).await?;
    }
    let event_date = body.event_date.as_deref().map(parse_date).transpose()?;
    let parent_id = match &body.parent {
        Some(parent) => Some(
            album_for(&state, &user, parent, AlbumAction::Edit)
                .await?
                .row
                .id,
        ),
        None => None,
    };
    let visibility: Visibility = body.visibility.map_or(Visibility::Private, Into::into);
    let secret = (visibility == Visibility::Unlisted)
        .then(|| Secret::generate(&mut rand::rng()).expose().to_owned());

    let row = albums::create(
        &state.db,
        &albums::NewAlbum {
            owner_id: user.user_id,
            parent_id,
            title: &title,
            description: &body.description,
            time_zone: body.time_zone.as_deref(),
            sort_order: body.sort_order.map(SortOrder::as_str),
            event_date,
            visibility: albums::visibility_name(visibility),
            secret: secret.as_deref(),
        },
    )
    .await?;
    let row = match body.default_category.as_deref().filter(|c| !c.is_empty()) {
        Some(slug) => {
            let category = category_id(&state, slug).await?;
            sqlx::query!(
                "UPDATE albums SET default_category_id = $2 WHERE id = $1",
                row.id,
                category
            )
            .execute(&state.db)
            .await?;
            albums::by_id(&state.db, row.id)
                .await?
                .ok_or(ApiError::NotFound)?
        }
        None => row,
    };
    tracing::info!(album = row.short_id, by = %user.user_id, visibility = albums::visibility_name(visibility), "album created");
    Ok((
        StatusCode::CREATED,
        Json(respond(&state, &row, true).await?),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct AlbumQuery {
    /// The secret from an unlisted link.
    pub secret: Option<String>,
}

/// A slice of a long list, for endless scrolling.
#[derive(Debug, Deserialize, IntoParams)]
pub struct PageQuery {
    /// Entries to skip.
    pub offset: Option<u32>,
    /// Entries to return, at most 200. Without it, all.
    pub limit: Option<u32>,
}

impl PageQuery {
    pub(crate) fn page(&self) -> albums::Page {
        albums::Page {
            offset: i64::from(self.offset.unwrap_or(0)),
            limit: self.limit.map(|l| i64::from(l.min(200))),
        }
    }
}

/// One album. Answers 404 when the visitor may not open it, as for an album
/// that doesn't exist.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}",
    tag = "albums",
    params(("id" = String, Path), AlbumQuery),
    responses(
        (status = OK, body = AlbumDetail),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The album needs a password"),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn get_album(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    visit: Visit,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    ClientIp(ip): ClientIp,
    headers: axum::http::HeaderMap,
) -> Result<Json<AlbumDetail>, ApiError> {
    let secret = query.secret.as_deref();
    let opened = open_album(&state, user.as_ref(), &visit, &id, secret).await?;
    require_check(&state, &headers, user.as_ref(), ip, &opened).await?;
    let actor = user.as_ref().map(SessionUser::actor).transpose()?;
    let viewer = viewer(actor.as_ref());
    let presented = secret.and_then(|s| Secret::parse(s).ok());

    // The user's own shares on the path and among the children, so each
    // album's share follows from its own path.
    let children = albums::children(&state.db, opened.row.id).await?;
    let own_shares = match &user {
        Some(u) if !actor.as_ref().is_some_and(|a| a.role.is_admin()) => {
            let ids: Vec<Uuid> = opened
                .path
                .iter()
                .map(|p| p.id)
                .chain(children.iter().map(|c| c.id))
                .collect();
            crate::shares::own(&state.db, u.user_id, &ids).await?
        }
        _ => std::collections::HashMap::new(),
    };
    let share_from = |path: &[PathRow]| {
        effective_share(path.iter().map(|p| p.id), |id| own_shares.get(id).copied())
    };

    // Ancestors the visitor may see, from the top down.
    let effective = albums::effective_on_path(&opened.path);
    let breadcrumbs = opened.path[1..]
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, ancestor)| {
            let e = &effective[&ancestor.id];
            let required = albums::required_secret(&opened.path, e);
            let access = AlbumAccess {
                effective: e,
                owner: ancestor.owner_id,
                shared_with_viewer: share_from(&opened.path[i + 1..]).is_some(),
            };
            let request = OpenRequest {
                presented_secret: presented.as_ref(),
                required_secret: required.as_ref(),
                unlocked_passwords: &[],
            };
            can_open(&access, &viewer, &request) != OpenDecision::NotFound
        })
        .map(|(_, a)| Crumb {
            id: a.short_id.clone(),
            slug: a.slug.clone(),
            title: a.title.clone(),
        })
        .collect();

    // Child albums whose own level is public, and private ones the visitor
    // may open. Unlisted children never appear.
    let child_effective = albums::effective_with(&opened.path, &children);
    // A child's share: its own, else the one of the album it is in.
    let child_share = |row: &AlbumRow| own_shares.get(&row.id).copied().or(opened.share);
    let listed: Vec<AlbumRow> = children
        .into_iter()
        .filter(|row| {
            let child = ChildAlbum {
                id: row.id,
                visibility: albums::parse_visibility(&row.visibility),
                owner: row.owner_id,
                shared_with_viewer: child_share(row).is_some(),
            };
            is_listed_child(&child, &viewer)
        })
        .collect();
    let mut ids: Vec<Uuid> = listed.iter().map(|r| r.id).collect();
    ids.push(opened.row.id);
    let stats = albums::stats(&state.db, &ids, state.hdr_delivery().await?).await?;
    let site_metadata = state.metadata_default().await?;
    let children = listed
        .iter()
        .map(|row| {
            let facts = facts(row, &child_effective[&row.id], child_share(row));
            let can_edit =
                check_album(actor.as_ref(), AlbumAction::Edit, &facts) == Decision::Allow;
            let mut album = album_response(row, stats.get(&row.id), can_edit, &site_metadata);
            album.can_manage_media =
                check_album(actor.as_ref(), AlbumAction::ManageMedia, &facts) == Decision::Allow;
            album
        })
        .collect();

    let link_secret = if opened.can_edit {
        albums::required_secret(&opened.path, &opened.effective).map(|s| s.expose().to_owned())
    } else {
        None
    };
    let mut album = album_response(
        &opened.row,
        stats.get(&opened.row.id),
        opened.can_edit,
        &site_metadata,
    );
    album.can_manage_media = opened.can_manage_media;
    album.shared_as = opened.share.map(Into::into);
    Ok(Json(AlbumDetail {
        album,
        breadcrumbs,
        children,
        effective_visibility: opened.effective.visibility.into(),
        noindex: !indexable(&state, &opened.row).await?,
        link_secret,
        defaults: if opened.can_edit {
            Some(AlbumDefaults::load(&state).await?)
        } else {
            None
        },
        counts: super::counts::public_counts(
            &state,
            &opened.row,
            crate::counters::Target::Album(opened.row.id),
        )
        .await?,
    }))
}

/// An ancestor in the breadcrumb trail.
#[derive(Debug, Serialize, ToSchema)]
pub struct Crumb {
    pub id: String,
    pub slug: String,
    pub title: String,
}

/// An album with its place in the tree.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumDetail {
    #[serde(flatten)]
    pub album: Album,
    /// Ancestors the visitor may see, from the top down.
    pub breadcrumbs: Vec<Crumb>,
    /// Child albums the visitor may see listed.
    pub children: Vec<Album>,
    /// The level that applies, taking ancestors into account: the strictest
    /// along the path.
    pub effective_visibility: VisibilityLevel,
    /// The page must not be indexed: always, unless the album is public,
    /// has no password, and allows search engines (its own choice or the
    /// site's default) with at least one engine allowed.
    pub noindex: bool,
    /// The secret for sharing links (`/a/{slug}~{secret}`), when the album is
    /// unlisted. Only for those who may change the album.
    pub link_secret: Option<String>,
    /// What the album has where it doesn't choose for itself: the site's
    /// defaults. Only for those who may change the album.
    pub defaults: Option<AlbumDefaults>,
    /// Its own counts (page views, archive downloads, shares), all time,
    /// as far as visitors see them; null when the album shows none.
    pub counts: Option<super::counts::PublicCounts>,
}

/// The site's defaults for album settings, which albums follow unless they
/// choose for themselves.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumDefaults {
    pub sort_order: SortOrder,
    pub downloads: DownloadSetting,
    pub archive_videos: bool,
    /// Whether search engines may index public albums.
    pub search_engines: bool,
    /// Which counters visitors see.
    pub counts: ShowCountsDefault,
}

impl AlbumDefaults {
    pub(crate) async fn load(state: &AppState) -> Result<Self, ApiError> {
        use crate::settings::{
            ARCHIVE_VIDEOS_DEFAULT, DOWNLOADS_DEFAULT, SEARCH_ENGINES_DEFAULT, SORT_ORDER_DEFAULT,
        };
        Ok(Self {
            sort_order: SortOrder::parse(&state.settings.get(&SORT_ORDER_DEFAULT).await?),
            downloads: DownloadSetting::parse(&state.settings.get(&DOWNLOADS_DEFAULT).await?),
            archive_videos: state.settings.get(&ARCHIVE_VIDEOS_DEFAULT).await?,
            search_engines: state.settings.get(&SEARCH_ENGINES_DEFAULT).await?,
            counts: {
                let shown = super::counts::site_shown(state).await?;
                ShowCountsDefault {
                    views: shown.views,
                    downloads: shown.downloads,
                    shares: shown.shares,
                }
            },
        })
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MoveAlbum {
    /// Short ID of the new parent album, or null for the top level.
    pub parent: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MoveResult {
    pub album: Album,
    /// The move made this album or one of its descendants less visible
    /// (stricter visibility, or reachable through another unlisted link).
    /// Old media URLs of the affected photos stop working.
    pub less_visible: bool,
}

/// Moves an album, with everything in it, under another parent. The album's
/// URL stays the same.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/move",
    tag = "albums",
    request_body = MoveAlbum,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = MoveResult),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "The move would create a loop"),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn move_album(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<MoveAlbum>,
) -> Result<Json<MoveResult>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    let (new_parent, new_path) = match &body.parent {
        Some(parent) => {
            let parent = album_for(&state, &user, parent, AlbumAction::Edit).await?;
            if parent.path.iter().any(|p| p.id == album.row.id) {
                return Err(ApiError::Invalid(
                    "parent: an album can't be moved into itself or one of its albums".into(),
                ));
            }
            (Some(parent.row.id), parent.path)
        }
        None => (None, Vec::new()),
    };

    let tree = albums::tree_around(&state.db, album.row.id).await?;
    let subtree_ids = albums::subtree_ids(&tree, album.row.id);
    let subtree: Vec<PathRow> = tree
        .iter()
        .filter(|r| subtree_ids.contains(&r.id))
        .cloned()
        .collect();
    let before = albums::effective_with(&tree, &[]);
    let after = albums::effective_after_move(&subtree, album.row.id, new_parent, &new_path);
    let stricter = albums::became_stricter(&before, &after, &subtree_ids);

    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "UPDATE albums SET parent_id = $2, updated_at = now() WHERE id = $1",
        album.row.id,
        new_parent
    )
    .execute(&mut *tx)
    .await?;
    albums::refresh_effective(&mut tx, album.row.id).await?;
    albums::renew_media_keys(&mut tx, &stricter).await?;
    tx.commit().await?;
    tracing::info!(album = album.row.short_id, by = %user.user_id, less_visible = !stricter.is_empty(), "album moved");
    // It may show other metadata under its new parent.
    crate::media::downloads::ahead::changed(
        &state.db,
        &state.settings,
        crate::media::downloads::ahead::Scope::Album(album.row.id),
    )
    .await;
    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(MoveResult {
        album: respond(&state, &row, true).await?,
        less_visible: !stricter.is_empty(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct AlbumDeleteQuery {
    /// Skip the trash and delete at once, with every stored file. This can't
    /// be undone.
    #[serde(default)]
    pub permanently: bool,
    /// Keep the photos and videos: before the album goes, they become
    /// photos without an album, which only their owner and admins see.
    /// Restoring the album later doesn't bring them back.
    #[serde(default)]
    pub keep_media: bool,
}

/// Moves an album and all its albums to the trash, or deletes it
/// permanently with everything in it.
#[utoipa::path(
    delete,
    path = "/api/v1/albums/{id}",
    tag = "albums",
    params(("id" = String, Path), AlbumDeleteQuery, ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn trash_album(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<AlbumDeleteQuery>,
) -> Result<StatusCode, ApiError> {
    if query.permanently {
        // Also from the trash: the album may be in it already.
        let row = trashed_or_live(&state, &user, &id).await?;
        if query.keep_media {
            let kept = albums::unfile_media(&mut *state.db.acquire().await?, row.id).await?;
            tracing::info!(album = id, kept, "photos kept without an album");
        }
        crate::trash::purge_album(&state.db, &state.storage, row.id).await?;
        tracing::info!(album = id, by = %user.user_id, "album deleted permanently");
        return Ok(StatusCode::NO_CONTENT);
    }
    let album = album_for(&state, &user, &id, AlbumAction::Delete).await?;
    if query.keep_media {
        let mut tx = state.db.begin().await?;
        let kept = albums::unfile_media(&mut tx, album.row.id).await?;
        albums::trash(&mut *tx, album.row.id).await?;
        tx.commit().await?;
        tracing::info!(
            album = album.row.short_id,
            kept,
            "photos kept without an album"
        );
    } else {
        albums::trash(&state.db, album.row.id).await?;
    }
    albums::refresh_effective(&mut *state.db.acquire().await?, album.row.id).await?;
    tracing::info!(album = album.row.short_id, by = %user.user_id, "album moved to the trash");
    Ok(StatusCode::NO_CONTENT)
}

/// An album, in the trash or not, that the user may delete. Albums in the
/// trash exist only for those who may delete them.
async fn trashed_or_live(
    state: &AppState,
    user: &SessionUser,
    short_id: &str,
) -> Result<AlbumRow, ApiError> {
    ShortId::parse(short_id).map_err(|_| ApiError::NotFound)?;
    let row = albums::by_short_id(&state.db, short_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let path = albums::path(&state.db, row.id).await?;
    let effective = albums::effective_on_path(&path)
        .remove(&row.id)
        .expect("on its own path");
    match check_album(
        Some(&user.actor()?),
        AlbumAction::Delete,
        &facts(&row, &effective, None),
    ) {
        Decision::Allow => Ok(row),
        _ if path.iter().any(|p| p.trashed) => Err(ApiError::NotFound),
        denied => Err(denied.into()),
    }
}

/// Restores an album from the trash, with the albums that went to the trash
/// together with it.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/restore",
    tag = "albums",
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Album),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The parent album is in the trash too"),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn restore_album(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Album>, ApiError> {
    ShortId::parse(&id).map_err(|_| ApiError::NotFound)?;
    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    if row.trashed_at.is_none() {
        return Err(ApiError::NotFound);
    }
    let path = albums::path(&state.db, row.id).await?;
    let effective = albums::effective_on_path(&path)
        .remove(&row.id)
        .expect("on its own path");
    let actor = user.actor()?;
    match check_album(
        Some(&actor),
        AlbumAction::Delete,
        &facts(&row, &effective, None),
    ) {
        Decision::Allow => {}
        // Albums in the trash are visible only to those who may restore them.
        _ => return Err(ApiError::NotFound),
    }
    if path[1..].iter().any(|p| p.trashed) {
        return Err(ApiError::Conflict(
            "the parent album is in the trash; restore it first".into(),
        ));
    }
    albums::restore(&state.db, row.id).await?;
    albums::refresh_effective(&mut *state.db.acquire().await?, row.id).await?;
    tracing::info!(album = row.short_id, by = %user.user_id, "album restored");
    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(respond(&state, &row, true).await?))
}

/// `null` in JSON sets a field to null; a missing field leaves it unchanged.
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// Fields to change; missing fields stay as they are.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct AlbumChanges {
    pub title: Option<String>,
    /// A new URL slug. The old URL keeps working and redirects here.
    pub slug: Option<String>,
    pub description: Option<String>,
    /// IANA time zone name, or null for the site default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub time_zone: Option<Option<String>>,
    /// How it sorts its photos, or null for the site's default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<SortOrder>)]
    pub sort_order: Option<Option<SortOrder>>,
    /// `YYYY-MM-DD`, or null for none.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub event_date: Option<Option<String>>,
    /// Short ID of a photo in this album, or null for the first in sort order.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub cover: Option<Option<String>>,
    /// Slug of the category its photos have unless set otherwise, or null
    /// for none.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub default_category: Option<Option<String>>,
    /// The metadata visitors see, or null to show the same as the parent
    /// album (or the site's default). Applies to child albums without
    /// their own choice, at once.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Vec<MetadataFieldName>>)]
    pub metadata_shown: Option<Option<Vec<MetadataFieldName>>>,
    /// Whether search engines may index the album, or null for the site's
    /// default. Only public albums without a password are ever indexed.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<bool>)]
    pub search_engines: Option<Option<bool>>,
    /// What visitors may download, or null for the site's default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<DownloadSetting>)]
    pub downloads: Option<Option<DownloadSetting>>,
    /// Whether the album's archive includes its videos, or null for the
    /// site's default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<bool>)]
    pub archive_videos: Option<Option<bool>>,
    /// Whether visitors see the view counts, or null for the site's default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<bool>)]
    pub show_views: Option<Option<bool>>,
    /// Whether visitors see the download counts, or null for the site's
    /// default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<bool>)]
    pub show_downloads: Option<Option<bool>>,
    /// Whether visitors see the share counts, or null for the site's default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<bool>)]
    pub show_shares: Option<Option<bool>>,
    /// The call-to-action button's label, at most 60 characters; empty
    /// removes it. The button shows only when label and address are set.
    pub button_label: Option<String>,
    /// The button's `https://` or `http://` address; empty removes it.
    pub button_url: Option<String>,
    /// The title for search results and link previews, at most 200
    /// characters; empty uses the album's title.
    pub seo_title: Option<String>,
    /// The description for search results and link previews, at most 500
    /// characters; empty uses the album's description.
    pub seo_description: Option<String>,
}

/// A category's ID from its slug, for album and photo changes.
pub(super) async fn category_id(state: &AppState, slug: &str) -> Result<Uuid, ApiError> {
    Ok(crate::categories::by_slug(&state.db, slug)
        .await?
        .ok_or_else(|| ApiError::Invalid(format!("category: there is no category {slug:?}")))?
        .id)
}

/// Changes an album's title, description, button, SEO texts, time zone, sort order, event date,
/// cover, default category or the metadata it shows.
#[utoipa::path(
    patch,
    path = "/api/v1/albums/{id}",
    tag = "albums",
    request_body = AlbumChanges,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Album),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn update_album(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(changes): Json<AlbumChanges>,
) -> Result<Json<Album>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?.row;
    let title = changes.title.as_deref().map(check_title).transpose()?;
    if let Some(description) = &changes.description {
        check_description(description)?;
    }
    if let Some(Some(zone)) = &changes.time_zone {
        check_time_zone(&state, zone).await?;
    }
    let button_label = changes
        .button_label
        .as_deref()
        .map(|v| check_text("button_label", v, MAX_BUTTON_LABEL))
        .transpose()?;
    let button_url = changes
        .button_url
        .as_deref()
        .map(check_button_url)
        .transpose()?;
    let seo_title = changes
        .seo_title
        .as_deref()
        .map(|v| check_text("seo_title", v, MAX_SEO_TITLE))
        .transpose()?;
    let seo_description = changes
        .seo_description
        .as_deref()
        .map(|v| check_text("seo_description", v, MAX_SEO_DESCRIPTION))
        .transpose()?;
    let event_date = match &changes.event_date {
        Some(Some(date)) => Some(Some(parse_date(date)?)),
        Some(None) => Some(None),
        None => None,
    };
    let cover: Option<Option<Uuid>> = match &changes.cover {
        Some(Some(short_id)) => {
            let item = sqlx::query_scalar!(
                "SELECT id FROM media_items WHERE short_id = $1 AND album_id = $2 AND trashed_at IS NULL",
                short_id,
                album.id
            )
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| ApiError::Invalid("cover: not a photo or video in this album".into()))?;
            Some(Some(item))
        }
        Some(None) => Some(None),
        None => None,
    };

    let new_slug = match &changes.slug {
        Some(slug) if *slug != album.slug => Some(check_new_slug(&state, slug, album.id).await?),
        _ => None,
    };
    let default_category: Option<Option<Uuid>> = match &changes.default_category {
        Some(Some(slug)) => Some(Some(category_id(&state, slug).await?)),
        Some(None) => Some(None),
        None => None,
    };

    let mut tx = state.db.begin().await?;
    if let Some(slug) = &new_slug {
        // Taking back a former slug of this album removes its redirect.
        crate::redirects::remove_album_slug(&mut *tx, slug).await?;
        sqlx::query!("UPDATE albums SET slug = $2 WHERE id = $1", album.id, slug)
            .execute(&mut *tx)
            .await?;
        crate::redirects::add_album(&mut tx, &album.slug, album.id).await?;
        tracing::info!(
            album = album.short_id,
            from = album.slug,
            to = slug,
            "slug changed"
        );
    }
    let metadata_shown: Option<Option<serde_json::Value>> =
        changes.metadata_shown.as_ref().map(|names| {
            names.as_ref().map(|names| {
                serde_json::to_value(super::metadata::policy(names)).expect("policies serialize")
            })
        });
    sqlx::query!(
        "UPDATE albums SET
             title = coalesce($2, title),
             description = coalesce($3, description),
             time_zone = CASE WHEN $4 THEN $5 ELSE time_zone END,
             sort_order = CASE WHEN $19 THEN $6 ELSE sort_order END,
             event_date = CASE WHEN $7 THEN $8 ELSE event_date END,
             cover_item_id = CASE WHEN $9 THEN $10 ELSE cover_item_id END,
             default_category_id = CASE WHEN $11 THEN $12 ELSE default_category_id END,
             metadata_shown = CASE WHEN $13 THEN $14 ELSE metadata_shown END,
             search_engines = CASE WHEN $15 THEN $16 ELSE search_engines END,
             downloads = CASE WHEN $20 THEN $17 ELSE downloads END,
             archive_videos = CASE WHEN $21 THEN $18 ELSE archive_videos END,
             updated_at = now()
         WHERE id = $1",
        album.id,
        title,
        changes.description,
        changes.time_zone.is_some(),
        changes.time_zone.clone().flatten(),
        changes.sort_order.flatten().map(SortOrder::as_str),
        event_date.is_some(),
        event_date.flatten(),
        cover.is_some(),
        cover.flatten(),
        default_category.is_some(),
        default_category.flatten(),
        metadata_shown.is_some(),
        metadata_shown.clone().flatten(),
        changes.search_engines.is_some(),
        changes.search_engines.flatten(),
        changes.downloads.flatten().map(DownloadSetting::as_str),
        changes.archive_videos.flatten(),
        changes.sort_order.is_some(),
        changes.downloads.is_some(),
        changes.archive_videos.is_some(),
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE albums SET
             show_views = CASE WHEN $2 THEN $3 ELSE show_views END,
             show_downloads = CASE WHEN $4 THEN $5 ELSE show_downloads END,
             show_shares = CASE WHEN $6 THEN $7 ELSE show_shares END,
             button_label = coalesce($8, button_label),
             button_url = coalesce($9, button_url),
             seo_title = coalesce($10, seo_title),
             seo_description = coalesce($11, seo_description)
         WHERE id = $1",
        album.id,
        changes.show_views.is_some(),
        changes.show_views.flatten(),
        changes.show_downloads.is_some(),
        changes.show_downloads.flatten(),
        changes.show_shares.is_some(),
        changes.show_shares.flatten(),
        button_label,
        button_url,
        seo_title,
        seo_description,
    )
    .execute(&mut *tx)
    .await?;
    if metadata_shown.is_some() {
        // Child albums without their own choice follow.
        albums::refresh_effective(&mut tx, album.id).await?;
        tracing::info!(album = album.short_id, "metadata shown changed");
    }
    tx.commit().await?;
    if metadata_shown.is_some() || changes.downloads.is_some() {
        crate::media::downloads::ahead::changed(
            &state.db,
            &state.settings,
            crate::media::downloads::ahead::Scope::Album(album.id),
        )
        .await;
    }
    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(respond(&state, &row, true).await?))
}

/// Public top-level albums, newest event first. Lists that cross albums
/// contain public albums only, whoever is looking.
#[utoipa::path(
    get,
    path = "/api/v1/albums",
    tag = "albums",
    params(PageQuery, OverviewQuery),
    responses((status = OK, body = Vec<Album>, headers(("x-total-count" = i64, description = "All public top-level albums, for page numbers")))),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_public_albums(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Query(page): Query<PageQuery>,
    Query(filter): Query<OverviewQuery>,
) -> Result<([(&'static str, String); 1], Json<Vec<Album>>), ApiError> {
    // The category filter: albums with public photos of it, in them or in
    // their child albums. An unknown category matches nothing.
    let only = match filter.category.as_deref().filter(|c| !c.is_empty()) {
        Some(slug) => Some(match crate::categories::by_slug(&state.db, slug).await? {
            Some(category) => albums::top_level_with_category(&state.db, category.id).await?,
            None => Vec::new(),
        }),
        None => None,
    };
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM albums
           WHERE parent_id IS NULL AND visibility = 'public' AND trashed_at IS NULL
             AND ($1::uuid[] IS NULL OR id = ANY($1))"#,
        only.as_deref(),
    )
    .fetch_one(&state.db)
    .await?;
    // "Most viewed" only while visitors see view counts.
    let sort = filter.sort.unwrap_or_default();
    if sort != super::counts::ListSort::Default && !super::counts::site_shown(&state).await?.views {
        return Err(ApiError::Invalid(
            "sort: this site doesn't show how often albums were viewed".into(),
        ));
    }
    let list = public_album_list(
        &state,
        user.as_ref(),
        None,
        only.as_deref(),
        Some(page.page()),
        sort.views_since(&state).await?,
    )
    .await?;
    Ok(([("x-total-count", total.to_string())], Json(list)))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct OverviewQuery {
    /// Only albums with photos of this category (its slug).
    pub category: Option<String>,
    /// `views_30d` or `views_all`: most viewed album pages first. Only while
    /// the site shows visitors view counts (`counts.public_views`).
    #[param(inline)]
    pub sort: Option<super::counts::ListSort>,
}

/// Public top-level albums, of one owner if given: the homepage and profile
/// pages. Never anything unlisted or private.
pub(super) async fn public_album_list(
    state: &AppState,
    visitor: Option<&SessionUser>,
    owner: Option<Uuid>,
    only: Option<&[Uuid]>,
    page: Option<albums::Page>,
    views_since: Option<Date>,
) -> Result<Vec<Album>, ApiError> {
    let page = page.unwrap_or(albums::Page {
        offset: 0,
        limit: None,
    });
    let rows = albums::public_top_level(&state.db, owner, only, page, views_since).await?;
    let actor = visitor.map(SessionUser::actor).transpose()?;
    // Top-level public albums are effectively public.
    let public = Effective {
        visibility: leafshutter_core::visibility::Visibility::Public,
        secret_of: None,
        passwords: Vec::new(),
    };
    let Json(list) = list_response(state, rows, |row| {
        check_album(
            actor.as_ref(),
            AlbumAction::Edit,
            &facts(row, &public, None),
        ) == Decision::Allow
    })
    .await?;
    Ok(list)
}

/// The albums the signed-in user manages: their own, or every album for
/// admins. Newest event first.
#[utoipa::path(
    get,
    path = "/api/v1/admin/albums",
    tag = "albums",
    params(SortQuery),
    responses((status = OK, body = Vec<Album>), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_managed_albums(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<SortQuery>,
) -> Result<Json<Vec<Album>>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let all = user.actor()?.role.is_admin();
    let mut rows = albums::managed_by(&state.db, user.user_id, all).await?;
    let sort = query.sort.unwrap_or_default();
    if sort != super::counts::ListSort::Default {
        // Most viewed album pages first; the usual order among equals.
        let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
        let since = super::counts::since(&state).await?;
        let windows = super::counts::album_windows(&state.db, &ids, since).await?;
        let views = |row: &AlbumRow| {
            windows.get(&row.id).map_or(0, |w| match sort {
                super::counts::ListSort::ViewsRecent => w.last_30_days.views,
                _ => w.all_time.views,
            })
        };
        rows.sort_by_key(|row| std::cmp::Reverse(views(row)));
    }
    list_response(&state, rows, |_| true).await
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct SortQuery {
    /// `views_30d` or `views_all`: most viewed first.
    #[param(inline)]
    pub sort: Option<super::counts::ListSort>,
}

async fn list_response(
    state: &AppState,
    rows: Vec<AlbumRow>,
    can_edit: impl Fn(&AlbumRow) -> bool,
) -> Result<Json<Vec<Album>>, ApiError> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let stats = albums::stats(&state.db, &ids, state.hdr_delivery().await?).await?;
    let site_metadata = state.metadata_default().await?;
    Ok(Json(
        rows.iter()
            .map(|row| album_response(row, stats.get(&row.id), can_edit(row), &site_metadata))
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MoveMedia {
    /// Short IDs of the photos and videos to move, in their new order.
    pub items: Vec<String>,
    /// Put them directly before this item.
    pub before: Option<String>,
    /// Put them directly after this item. Without `before` or `after`, they
    /// go to the end.
    pub after: Option<String>,
}

/// Moves photos and videos to a position in the album's manual order. The
/// album switches to manual order.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/media/order",
    tag = "albums",
    request_body = MoveMedia,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn move_media(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<MoveMedia>,
) -> Result<StatusCode, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::ManageMedia)
        .await?
        .row;
    if body.items.is_empty() {
        return Err(ApiError::Invalid(
            "items: name at least one photo or video".into(),
        ));
    }
    let position = match (&body.before, &body.after) {
        (Some(_), Some(_)) => {
            return Err(ApiError::Invalid(
                "use either before or after, not both".into(),
            ));
        }
        (Some(before), None) => Position::Before(before),
        (None, Some(after)) => Position::After(after),
        (None, None) => Position::End,
    };
    match albums::order::move_items(&state.db, album.id, &body.items, position).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(OrderError::Database(e)) => Err(e.into()),
        Err(other) => Err(ApiError::Invalid(other.to_string())),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetVisibility {
    pub visibility: VisibilityLevel,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VisibilityResult {
    pub album: Album,
    /// This album or one of its descendants became less visible. Their old
    /// media URLs stop working.
    pub less_visible: bool,
    /// The secret for sharing links, when the album is now unlisted.
    pub link_secret: Option<String>,
}

/// Sets an album's own visibility level. Becoming unlisted creates a secret
/// link; leaving unlisted deletes it, so an old link never works again.
#[utoipa::path(
    put,
    path = "/api/v1/albums/{id}/visibility",
    tag = "albums",
    request_body = SetVisibility,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = VisibilityResult),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn set_visibility(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<SetVisibility>,
) -> Result<Json<VisibilityResult>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    let level: Visibility = body.visibility.into();
    let current = albums::parse_visibility(&album.row.visibility);
    let secret = match level {
        Visibility::Unlisted if current == Visibility::Unlisted => album.row.secret.clone(),
        Visibility::Unlisted => Some(Secret::generate(&mut rand::rng()).expose().to_owned()),
        Visibility::Public | Visibility::Private => None,
    };

    let mut tx = state.db.begin().await?;
    // Lock the album, so two changes can't both decide on the old state.
    sqlx::query!(
        "SELECT id FROM albums WHERE id = $1 FOR UPDATE",
        album.row.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let tree = albums::tree_around(&mut *tx, album.row.id).await?;
    let before = albums::effective_with(&tree, &[]);
    let mut changed = tree.clone();
    for row in changed.iter_mut().filter(|r| r.id == album.row.id) {
        row.visibility = albums::visibility_name(level).to_owned();
        row.secret.clone_from(&secret);
    }
    let after = albums::effective_with(&changed, &[]);
    let subtree = albums::subtree_ids(&tree, album.row.id);
    let stricter = albums::became_stricter(&before, &after, &subtree);

    sqlx::query!(
        "UPDATE albums SET visibility = $2, secret = $3, updated_at = now() WHERE id = $1",
        album.row.id,
        albums::visibility_name(level),
        secret,
    )
    .execute(&mut *tx)
    .await?;
    albums::refresh_effective(&mut tx, album.row.id).await?;
    let renewed = albums::renew_media_keys(&mut tx, &stricter).await?;
    tx.commit().await?;
    tracing::info!(album = album.row.short_id, by = %user.user_id, visibility = albums::visibility_name(level), renewed, "visibility changed");

    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let path = albums::path(&state.db, row.id).await?;
    let effective = albums::effective_on_path(&path)
        .remove(&row.id)
        .expect("on its own path");
    Ok(Json(VisibilityResult {
        album: respond(&state, &row, true).await?,
        less_visible: !stricter.is_empty(),
        link_secret: albums::required_secret(&path, &effective).map(|s| s.expose().to_owned()),
    }))
}

/// An album password typed by a visitor.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UnlockAlbum {
    pub password: String,
    /// The secret from the album's URL, for unlisted albums.
    pub secret: Option<String>,
}

/// Unlocks a password-protected album for the visitor's browser session.
/// A right password sets the cookie `__Host-ls_visit`, which ends when the
/// browser is closed; access ends after 24 hours at the latest, and when
/// the password changes. It covers the album's child albums and photos,
/// unless they have a password of their own: then the album answers
/// `password_required` again, for that one. Wrong passwords are limited per
/// client address and album (`wrong_password`, then `too_many_requests`).
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/unlock",
    tag = "albums",
    request_body = UnlockAlbum,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT, description = "Unlocked, or the visitor needed no password"),
        (status = FORBIDDEN, body = ErrorBody, description = "The password is wrong"),
        (status = NOT_FOUND, body = ErrorBody),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    ),
    security((), ("session" = []))
)]
pub async fn unlock_album(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    visit: Visit,
    Path(id): Path<String>,
    ClientIp(ip): ClientIp,
    headers: axum::http::HeaderMap,
    Json(body): Json<UnlockAlbum>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let album = match open_album(&state, user.as_ref(), &visit, &id, body.secret.as_deref()).await {
        Ok(_) => return Ok(StatusCode::NO_CONTENT.into_response()),
        Err(ApiError::PasswordRequired(_)) => {
            open_album_with(
                &state,
                user.as_ref(),
                &visit,
                &id,
                body.secret.as_deref(),
                false,
            )
            .await?
        }
        Err(other) => return Err(other),
    };
    // The first password on the path the visitor hasn't unlocked yet.
    let unlocked = crate::unlocks::unlocked(&state.db, &visit, &album.effective.passwords).await?;
    let Some(&locked) = album
        .effective
        .passwords
        .iter()
        .find(|id| !unlocked.contains(id))
    else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    state.limits.album_password(&state, ip, locked).await?;
    let stored: Option<String> =
        sqlx::query_scalar!("SELECT password_hash FROM albums WHERE id = $1", locked)
            .fetch_one(&state.db)
            .await?;
    let typed = body.password.chars().take(1024).collect::<String>();
    if !state.auth.passwords.verify(&typed, stored.as_deref()).await {
        state.limits.album_password_wrong(ip, locked);
        return Err(ApiError::WrongPassword);
    }
    let (token, new) = crate::unlocks::token_or_new(&headers);
    crate::unlocks::grant(&state.db, &token, locked).await?;
    tracing::info!(album = album.row.short_id, "album unlocked");
    let mut response = StatusCode::NO_CONTENT.into_response();
    if new {
        let cookie = crate::unlocks::cookie(token).to_string();
        response.headers_mut().insert(
            axum::http::header::SET_COOKIE,
            axum::http::HeaderValue::from_str(&cookie).map_err(anyhow::Error::from)?,
        );
    }
    Ok(response)
}

/// An album's own password; `null` removes it.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SetPassword {
    /// 4 to 200 characters, or `null` for none.
    pub password: Option<String>,
}

/// Shortest and longest album password, in characters. Short on purpose:
/// clients type it from a card or a message, and wrong guesses are limited.
const ALBUM_PASSWORD_MIN: usize = 4;
const ALBUM_PASSWORD_MAX: usize = 200;

/// Sets, changes or removes an album's password. Visitors then need it for
/// the album, its child albums and their photos; signed-in users with
/// access to the album don't. Any change ends every visitor's access, and a
/// new password gives the photos behind it new media keys, so their old
/// media URLs stop working.
#[utoipa::path(
    put,
    path = "/api/v1/albums/{id}/password",
    tag = "albums",
    request_body = SetPassword,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Album),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn set_password(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<SetPassword>,
) -> Result<Json<Album>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    let hash = match &body.password {
        Some(password) => {
            let length = password.chars().count();
            if !(ALBUM_PASSWORD_MIN..=ALBUM_PASSWORD_MAX).contains(&length) {
                return Err(ApiError::Invalid(format!(
                    "password: use {ALBUM_PASSWORD_MIN} to {ALBUM_PASSWORD_MAX} characters"
                )));
            }
            Some(state.auth.passwords.hash(password).await?)
        }
        None => None,
    };

    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "SELECT id FROM albums WHERE id = $1 FOR UPDATE",
        album.row.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let tree = albums::tree_around(&mut *tx, album.row.id).await?;
    let before = albums::effective_with(&tree, &[]);
    let mut changed = tree.clone();
    for row in changed.iter_mut().filter(|r| r.id == album.row.id) {
        row.has_password = hash.is_some();
    }
    let after = albums::effective_with(&changed, &[]);
    // Albums that were open to anyone with the link and now need a password.
    let stricter: Vec<Uuid> = albums::subtree_ids(&tree, album.row.id)
        .into_iter()
        .filter(|id| {
            before[id].passwords.is_empty()
                && !after[id].passwords.is_empty()
                && after[id].visibility != Visibility::Private
        })
        .collect();
    sqlx::query!(
        "UPDATE albums SET password_hash = $2, updated_at = now() WHERE id = $1",
        album.row.id,
        hash,
    )
    .execute(&mut *tx)
    .await?;
    albums::refresh_effective(&mut tx, album.row.id).await?;
    let ended = crate::unlocks::end(&mut *tx, album.row.id).await?;
    let renewed = albums::renew_media_keys(&mut tx, &stricter).await?;
    tx.commit().await?;
    tracing::info!(
        album = album.row.short_id,
        by = %user.user_id,
        password = hash.is_some(),
        ended,
        renewed,
        "album password changed"
    );
    let row = albums::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(respond(&state, &row, true).await?))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NewLink {
    /// The new secret for sharing links. The old link stops working at once.
    pub link_secret: String,
}

/// Replaces an unlisted album's secret link. The old link stops working at
/// once, and every photo reached through it gets a new media key, so old
/// media URLs stop working too.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/link",
    tag = "albums",
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = NewLink),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The album itself isn't unlisted"),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn renew_link(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<NewLink>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    if albums::parse_visibility(&album.row.visibility) != Visibility::Unlisted {
        return Err(ApiError::Conflict(
            "only an album whose own level is unlisted has a link of its own".into(),
        ));
    }
    let secret = Secret::generate(&mut rand::rng()).expose().to_owned();

    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "SELECT id FROM albums WHERE id = $1 FOR UPDATE",
        album.row.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let tree = albums::tree_around(&mut *tx, album.row.id).await?;
    let reached = albums::opened_by_secret_of(&tree, album.row.id);
    sqlx::query!(
        "UPDATE albums SET secret = $2, updated_at = now() WHERE id = $1",
        album.row.id,
        secret
    )
    .execute(&mut *tx)
    .await?;
    let renewed = albums::renew_media_keys(&mut tx, &reached).await?;
    tx.commit().await?;
    tracing::info!(album = album.row.short_id, by = %user.user_id, renewed, "unlisted link renewed");
    Ok(Json(NewLink {
        link_secret: secret,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ResolveQuery {
    /// The slug from the page URL (`/a/{slug}`).
    pub slug: String,
    /// The photo's short ID, for photo pages (`/a/{slug}/{photo}`).
    pub photo: Option<String>,
    /// The secret from an unlisted link.
    pub secret: Option<String>,
}

/// Where a page URL points now.
#[derive(Debug, Serialize, ToSchema)]
pub struct Resolved {
    /// The album's short ID.
    pub album: String,
    /// The album's current slug.
    pub slug: String,
    /// The photo's short ID, when one was asked for.
    pub photo: Option<String>,
    /// The URL is outdated: answer with a permanent redirect (301) to the
    /// current slug (and the photo's current album).
    pub redirect: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct OldLinkQuery {
    /// The old link's path, for example `/album/43n`.
    pub path: String,
}

/// Where an old link (from a site Leafshutter replaced) points now: the
/// album an admin redirected it to, under the same rules as opening the
/// album. Without the album's secret, an unlisted album is never found this
/// way, so a guessable old link can't lead to it.
#[utoipa::path(
    get,
    path = "/api/v1/old-links",
    tag = "albums",
    params(OldLinkQuery),
    responses((status = OK, body = Resolved), (status = NOT_FOUND, body = ErrorBody))
)]
pub async fn resolve_old_link(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Query(query): Query<OldLinkQuery>,
) -> Result<Json<Resolved>, ApiError> {
    let path = crate::redirects::old_link_path(&query.path).ok_or(ApiError::NotFound)?;
    let id = crate::redirects::album_for_path(&state.db, &path)
        .await?
        .ok_or(ApiError::NotFound)?;
    let album = albums::by_id(&state.db, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let opened = open_album_with(
        &state,
        user.as_ref(),
        &Visit::default(),
        &album.short_id,
        None,
        false,
    )
    .await?;
    crate::redirects::mark_path_used(&state.db, &path).await?;
    Ok(Json(Resolved {
        album: opened.row.short_id,
        slug: opened.row.slug,
        photo: None,
        redirect: true,
    }))
}

/// Finds the album (and photo) behind a page URL, following redirects from
/// old slugs. Answers 404 unless the visitor may open the target, so a
/// redirect never reveals a non-public album.
#[utoipa::path(
    get,
    path = "/api/v1/resolve",
    tag = "albums",
    params(ResolveQuery),
    responses((status = OK, body = Resolved), (status = NOT_FOUND, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn resolve(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Query(query): Query<ResolveQuery>,
) -> Result<Json<Resolved>, ApiError> {
    let secret = query.secret.as_deref();
    let (album, mut redirect) = match albums::by_slug(&state.db, &query.slug).await? {
        Some(row) => (row, false),
        None => {
            let id = crate::redirects::album_for_slug(&state.db, &query.slug)
                .await?
                .ok_or(ApiError::NotFound)?;
            (
                albums::by_id(&state.db, id)
                    .await?
                    .ok_or(ApiError::NotFound)?,
                true,
            )
        }
    };
    // The same rules as opening the album directly, except that a password
    // is asked for on the album's page.
    let opened = open_album_with(
        &state,
        user.as_ref(),
        &Visit::default(),
        &album.short_id,
        secret,
        false,
    )
    .await?;
    if redirect {
        crate::redirects::mark_used(&state.db, &query.slug).await?;
    }

    let mut target = opened.row;
    let photo = match &query.photo {
        None => None,
        Some(photo) => {
            let item = sqlx::query!(
                "SELECT m.short_id, a.short_id AS album_short_id FROM media_items m
                 JOIN albums a ON a.id = m.album_id
                 WHERE m.short_id = $1 AND m.trashed_at IS NULL",
                photo
            )
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::NotFound)?;
            if item.album_short_id != target.short_id {
                // The photo moved: follow it, if the visitor may see it there.
                let moved = open_album_with(
                    &state,
                    user.as_ref(),
                    &Visit::default(),
                    &item.album_short_id,
                    secret,
                    false,
                )
                .await?;
                target = moved.row;
                redirect = true;
            }
            Some(item.short_id)
        }
    };
    Ok(Json(Resolved {
        album: target.short_id,
        slug: target.slug,
        photo,
        redirect,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumItem {
    /// Short ID used in API paths.
    pub id: String,
    /// `image` or `video`.
    pub kind: String,
    pub title: String,
    /// The description, as the photo page shows it. Only for those who may
    /// change the album, so a tool can read and update captions without a
    /// request per photo.
    pub description: Option<String>,
    /// The uploaded file's name. Only for those who may change the album.
    pub filename: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub captured_at: Option<OffsetDateTime>,
    /// Derivatives exist; until then there is no image.
    pub processed: bool,
    /// A replacement file is waiting or being processed; the item shows its
    /// current version until then. Only for those who may change the album.
    pub replacing: Option<bool>,
    /// Hidden after a removal request: only the album's owner and admins see
    /// it. Only for those who may change the album.
    pub hidden: Option<bool>,
    /// The original's colour profile, for example `Display P3`, once
    /// processed. Only for those who may change the album.
    pub color_space: Option<String>,
    /// The photo has HDR data (a gain map, PQ or HLG).
    pub hdr: bool,
    /// HDR displays get the HDR version; off: always SDR. Only for those
    /// who may change the album.
    pub hdr_enabled: Option<bool>,
    /// Videos: length in milliseconds, once processed.
    pub duration_ms: Option<i32>,
    /// Videos: the chosen poster moment in milliseconds; null for the
    /// default. Only for those who may change the album.
    pub poster_time_ms: Option<i32>,
    /// Slug of its effective category: its own, otherwise the album's.
    pub category: Option<String>,
    /// The photo has its own choice, a category or none, instead of its
    /// album's default. Only for those who may change the album.
    pub category_set: Option<bool>,
    /// Every tag, camera and lens included. Only for those who may change
    /// the album.
    pub tags: Option<Vec<super::tags::Tag>>,
    /// For videos, the poster frame.
    pub image: Option<crate::media::images::Image>,
    /// Seconds the capture time was shifted by hand (#34); 0 when it is
    /// the time read from the file. Only for those who may change the album.
    pub capture_shift_seconds: Option<i32>,
    /// The owner's display name: for admins, on photos without an album of
    /// other users. Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

/// Photos of one camera in an album.
#[derive(Debug, Serialize, ToSchema)]
pub struct CameraGroup {
    /// Make and model; numbered when several bodies of one model took
    /// photos. Serial numbers are never shown.
    pub name: String,
    /// Short IDs of the photos and videos, in capture order.
    pub items: Vec<String>,
}

/// The cameras that took an album's photos and videos, for shifting their
/// capture times together (#34). Only for those who manage its photos.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/cameras",
    tag = "albums",
    params(("id" = String, Path)),
    responses(
        (status = OK, body = Vec<CameraGroup>),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_cameras(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<CameraGroup>>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::ManageMedia).await?;
    let groups = crate::db::metadata::camera_groups(&state.db, album.row.id).await?;
    Ok(Json(
        groups
            .into_iter()
            .map(|g| CameraGroup {
                name: g.name,
                items: g.items,
            })
            .collect(),
    ))
}

/// The photos and videos of an album, in the album's order. Visitors see
/// only processed items; those who may change the album see every item that
/// isn't in the trash. Answers 404 when the visitor may not open the album.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/media",
    tag = "albums",
    params(("id" = String, Path), AlbumQuery, PageQuery, SortQuery),
    responses(
        (status = OK, body = Vec<AlbumItem>, headers(("x-total-count" = i64, description = "All items the visitor sees, for page numbers"))),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The album needs a password"),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
#[allow(clippy::too_many_arguments)] // One extractor per query part.
pub async fn list_album_media(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    visit: Visit,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    Query(page): Query<PageQuery>,
    Query(sort): Query<SortQuery>,
    ClientIp(ip): ClientIp,
    headers: axum::http::HeaderMap,
) -> Result<([(&'static str, String); 1], Json<Vec<AlbumItem>>), ApiError> {
    let page = page.page();
    let album = open_album(&state, user.as_ref(), &visit, &id, query.secret.as_deref()).await?;
    require_check(&state, &headers, user.as_ref(), ip, &album).await?;
    // Most viewed first, for those who may change the album; visitors get
    // the album's order, which the photo view's neighbours follow too.
    let views_since = if album.can_manage_media {
        sort.sort.unwrap_or_default().views_since(&state).await?
    } else {
        None
    };
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM media_items
           WHERE album_id = $1 AND trashed_at IS NULL AND ($2 OR processed_at IS NOT NULL)
             AND ($3 OR hidden_at IS NULL)"#,
        album.row.id,
        album.can_manage_media,
        album.can_edit,
    )
    .fetch_one(&state.db)
    .await?;
    let rows = sqlx::query!(
        r#"SELECT m.id, m.short_id, m.kind, m.title, m.description, m.original_filename, m.captured_at,
                  m.processed_at IS NOT NULL AS "processed!", m.hdr_format IS NOT NULL AS "hdr!",
                  m.hdr_enabled, m.duration_ms, m.poster_time_ms,
                  coalesce(pc.slug, ac.slug) AS category,
                  (m.category_id IS NOT NULL OR m.category_none) AS "category_set!",
                  (SELECT o.color_space FROM media_files o
                   WHERE o.item_id = m.id AND o.role = 'original' AND o.item_version = m.version) AS color_space,
                  EXISTS (SELECT 1 FROM media_files r
                          WHERE r.item_id = m.id AND r.role = 'replacement') AS "replacing!",
                  m.hidden_at IS NOT NULL AS "hidden!", m.capture_shift_seconds
           FROM media_items m JOIN media_item_order o ON o.item_id = m.id AND o.album_id = $1
           JOIN albums a ON a.id = m.album_id
           LEFT JOIN categories pc ON pc.id = m.category_id
           LEFT JOIN categories ac ON ac.id = a.default_category_id AND NOT m.category_none
           WHERE m.album_id = $1 AND ($2 OR m.processed_at IS NOT NULL)
             -- Hidden after a removal request: for the album's owner and admins.
             AND ($6 OR m.hidden_at IS NULL)
           ORDER BY (SELECT coalesce(sum(c.views), 0) FROM media_counts c
                     WHERE $5::date IS NOT NULL AND c.item_id = m.id AND c.day >= $5) DESC,
                    o.position
           OFFSET $3 LIMIT $4"#,
        album.row.id,
        album.can_manage_media,
        page.offset,
        page.limit,
        views_since,
        album.can_edit,
    )
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    // Visitors get the exact capture time only when the album shows both
    // date and time.
    let policy = album.row.metadata_policy(&state.metadata_default().await?);
    let mut tags = if album.can_manage_media {
        crate::tags::on_items(&state.db, &ids).await?
    } else {
        Default::default()
    };
    let shows_capture = album.can_manage_media
        || (policy.shows(MetadataField::CaptureDate) && policy.shows(MetadataField::CaptureTime));
    Ok((
        [("x-total-count", total.to_string())],
        Json(
            rows.into_iter()
                .map(|r| AlbumItem {
                    image: images.remove(&r.id),
                    id: r.short_id,
                    kind: r.kind,
                    title: r.title,
                    description: album.can_manage_media.then_some(r.description),
                    filename: album.can_manage_media.then_some(r.original_filename),
                    captured_at: r.captured_at.filter(|_| shows_capture),
                    processed: r.processed,
                    replacing: album.can_manage_media.then_some(r.replacing),
                    hidden: album.can_manage_media.then_some(r.hidden),
                    color_space: r.color_space.filter(|_| album.can_manage_media),
                    hdr: r.hdr,
                    hdr_enabled: album.can_manage_media.then_some(r.hdr_enabled),
                    duration_ms: r.duration_ms,
                    poster_time_ms: r.poster_time_ms.filter(|_| album.can_manage_media),
                    category: r.category,
                    category_set: album.can_manage_media.then_some(r.category_set),
                    tags: album.can_manage_media.then(|| {
                        tags.remove(&r.id)
                            .unwrap_or_default()
                            .iter()
                            .map(Into::into)
                            .collect()
                    }),
                    capture_shift_seconds: album
                        .can_manage_media
                        .then_some(r.capture_shift_seconds),
                    owner: None,
                })
                .collect(),
        ),
    ))
}
