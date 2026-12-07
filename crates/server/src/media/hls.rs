//! `GET /media/{key}/{version}-{set}/hls/{name}`: a video's HLS playlists
//! and segments, with the same access rules as its images (see
//! [`super::serve`]). `{set}` is the rendition set's generation (see
//! [`super::encode`]); `{name}` is the file's path relative to the master
//! playlist, so the playlists' relative references resolve under one key.
//!
//! A player asks for a playlist and then a segment every few seconds. So that
//! each request doesn't cost database queries, the set's files and its
//! album's settings are kept in memory for a few seconds, and so is the
//! access decision for a session. A change of visibility, a renewed media
//! key or a deleted video therefore takes effect within [`TTL`], and cached
//! answers never outlive it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use super::serve::{Access, Grant, StoredFile, deliver, not_found};
use crate::albums::parse_visibility;
use crate::api::AppState;

/// How long a looked-up set and an access decision stay valid.
pub const TTL: Duration = Duration::from_secs(5);
/// Entries kept at most; beyond that the cache starts over.
const MAX_ENTRIES: usize = 10_000;

/// One rendition set: who may load it and its files by name.
#[derive(Debug)]
pub struct Set {
    access: Access,
    files: HashMap<String, (Uuid, String, i64)>,
    /// HDR delivery is on for the site and the video: its HDR files are
    /// served.
    hdr: bool,
}

type SetKey = (String, i32, i32);
/// A set and the hash of the request's credential (session cookie or API
/// token).
type DecisionKey = (SetKey, Vec<u8>);

/// Recently looked-up sets and access decisions.
#[derive(Default)]
pub struct Cache {
    sets: Mutex<HashMap<SetKey, (Instant, Arc<Set>)>>,
    /// (set, hash of the credential) → whether that session or token may
    /// load it.
    decisions: Mutex<HashMap<DecisionKey, (Instant, bool)>>,
}

impl Cache {
    /// Forgets everything, as if [`TTL`] had passed.
    #[cfg(test)]
    pub fn clear(&self) {
        self.sets.lock().expect("cache lock").clear();
        self.decisions.lock().expect("cache lock").clear();
    }
}

fn fresh<K: Clone + Eq + std::hash::Hash, V: Clone>(
    map: &Mutex<HashMap<K, (Instant, V)>>,
    key: &K,
) -> Option<V> {
    let map = map.lock().expect("cache lock");
    map.get(key)
        .filter(|(at, _)| at.elapsed() < TTL)
        .map(|(_, v)| v.clone())
}

fn remember<K: Eq + std::hash::Hash, V>(map: &Mutex<HashMap<K, (Instant, V)>>, key: K, value: V) {
    let mut map = map.lock().expect("cache lock");
    if map.len() >= MAX_ENTRIES {
        map.retain(|_, (at, _)| at.elapsed() < TTL);
        if map.len() >= MAX_ENTRIES {
            map.clear();
        }
    }
    map.insert(key, (Instant::now(), value));
}

/// The URL of a video's master playlist: with the HDR renditions
/// (`master-hdr.m3u8`), or SDR only.
pub fn url(media_key: &str, version: i32, set: i32, hdr: bool) -> String {
    let master = if hdr {
        "master-hdr.m3u8"
    } else {
        "master.m3u8"
    };
    format!("/media/{media_key}/{version}-{set}/hls/{master}")
}

/// Whether a file belongs to the HDR renditions (#51): the HDR master
/// playlist, or anything in a `…-hdr` folder.
pub fn is_hdr_file(name: &str) -> bool {
    name == "master-hdr.m3u8" || name.split('/').next().is_some_and(|d| d.ends_with("-hdr"))
}

fn content_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1 {
        "m3u8" => Some("application/vnd.apple.mpegurl"),
        "mp4" | "m4s" => Some("video/mp4"),
        _ => None,
    }
}

struct Row {
    file_id: Uuid,
    album_id: Option<Uuid>,
    name: Option<String>,
    storage_path: String,
    byte_size: i64,
    owner_id: Uuid,
    effective_visibility: String,
    effective_locked: bool,
    trashed: bool,
    hidden: bool,
    hdr_enabled: bool,
}

async fn load(state: &AppState, key: &SetKey) -> anyhow::Result<Option<Arc<Set>>> {
    if let Some(set) = fresh(&state.hls.sets, key) {
        return Ok(Some(set));
    }
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT f.id AS file_id, a.id AS "album_id?", f.name, f.storage_path, f.byte_size,
                  coalesce(a.owner_id, m.owner_id) AS "owner_id!",
                  -- Without an album: private to the owner (UNFILED_VISIBILITY).
                  coalesce(a.effective_visibility, 'private') AS "effective_visibility!",
                  coalesce(a.effective_locked, false) AS "effective_locked!",
                  (m.trashed_at IS NOT NULL OR coalesce(a.effective_trashed, false)) AS "trashed!",
                  m.hidden_at IS NOT NULL AS "hidden!", m.hdr_enabled
           FROM media_items m
           LEFT JOIN albums a ON a.id = m.album_id
           JOIN media_files f ON f.item_id = m.id AND f.role IN ('playlist', 'segment')
                              AND f.item_version = m.version AND f.generation = $3
           WHERE m.media_key = $1 AND m.version = $2 AND m.kind = 'video'"#,
        key.0,
        key.1,
        key.2,
    )
    .fetch_all(&state.db)
    .await?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let access = Access {
        album_id: first.album_id,
        owner_id: first.owner_id,
        visibility: parse_visibility(&first.effective_visibility),
        locked: first.effective_locked,
        trashed: first.trashed,
        hidden: first.hidden,
    };
    let hdr = first.hdr_enabled && state.hdr_delivery().await?;
    let files = rows
        .into_iter()
        .filter_map(|r| Some((r.name?, (r.file_id, r.storage_path, r.byte_size))))
        .collect();
    let set = Arc::new(Set { access, files, hdr });
    remember(&state.hls.sets, key.clone(), Arc::clone(&set));
    Ok(Some(set))
}

/// Whether the request may load the set; for non-public sets, the decision
/// per session is kept for [`TTL`].
async fn allowed(
    state: &AppState,
    key: &SetKey,
    set: &Set,
    headers: &HeaderMap,
) -> anyhow::Result<bool> {
    if set.access.allows(None, false) {
        return Ok(true);
    }
    let Some(credential) = crate::auth::credential_hash(headers) else {
        // No session or token: only an unlocked password can allow it,
        // which is never kept.
        return Ok(super::serve::decide(state, &set.access, headers).await? != Grant::Denied);
    };
    let decision_key = (key.clone(), credential);
    if let Some(decision) = fresh(&state.hls.decisions, &decision_key) {
        return Ok(decision);
    }
    let grant = super::serve::decide(state, &set.access, headers).await?;
    // Shares and unlocks are checked on every request, so a removed share
    // or a changed password closes running players at once.
    if !matches!(grant, Grant::Shared | Grant::Unlocked) {
        remember(&state.hls.decisions, decision_key, grant == Grant::Allowed);
    }
    Ok(grant != Grant::Denied)
}

pub async fn serve(
    State(state): State<AppState>,
    Path((key, version_set, name)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    match respond(&state, &key, &version_set, &name, &method, &headers).await {
        Ok(response) => response,
        Err(error) => {
            tracing::error!("cannot serve a video file: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn respond(
    state: &AppState,
    key: &str,
    version_set: &str,
    name: &str,
    method: &Method,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    let parsed = version_set
        .split_once('-')
        .and_then(|(v, s)| Some((v.parse::<i32>().ok()?, s.parse::<i32>().ok()?)));
    let (Some((version, set_generation)), Some(mime)) = (parsed, content_type(name)) else {
        return Ok(not_found());
    };
    if leafshutter_core::ids::Secret::parse(key).is_err() {
        return Ok(not_found());
    }
    let set_key = (key.to_owned(), version, set_generation);
    let Some(set) = load(state, &set_key).await? else {
        return Ok(not_found());
    };
    // Unknown names and denied requests look the same. HDR files exist
    // only while HDR delivery is on, as HDR photos' do.
    let Some((id, storage_path, byte_size)) = set
        .files
        .get(name)
        .filter(|_| set.hdr || !is_hdr_file(name))
    else {
        return Ok(not_found());
    };
    if !allowed(state, &set_key, &set, headers).await? {
        return Ok(not_found());
    }
    // Videos play only after the bot check (#93).
    if !crate::check::passed(state, headers).await? {
        return Ok(crate::media::serve::check_required());
    }
    let file = StoredFile {
        id: *id,
        storage_path: storage_path.clone(),
        byte_size: *byte_size,
    };
    deliver(state, &file, mime, set.access.public(), method, headers).await
}

#[cfg(test)]
mod tests;
