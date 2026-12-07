//! Who may see which album. See `docs/privacy-security.md#visibility`.
//!
//! - The most restrictive level along the album path wins.
//! - An album that is unlisted only because of an ancestor opens with that
//!   ancestor's secret. An album whose own level is unlisted opens only with
//!   its own secret and is never listed, not even inside an unlisted parent.
//! - Lists that cross albums contain public albums only. Search is the one
//!   exception, and it never shows other users' unlisted albums.
//!
//! The functions are generic over the album ID `K` and the user ID `U`, so
//! they work with database IDs and with plain numbers in tests alike.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::ids::Secret;

/// An album's own visibility level, ordered from least to most restrictive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Visibility {
    Public,
    Unlisted,
    Private,
}

/// One album as stored: its own settings, not yet combined with its ancestors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumNode<K> {
    pub id: K,
    pub parent: Option<K>,
    pub visibility: Visibility,
    pub has_password: bool,
}

/// An album's settings combined with those of all its ancestors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective<K> {
    pub visibility: Visibility,
    /// When the album is effectively unlisted: the album whose secret opens
    /// it. That is the album itself if its own level is unlisted, otherwise
    /// the nearest ancestor whose own level is unlisted.
    pub secret_of: Option<K>,
    /// Every password-protected album on the path, from the top down,
    /// including this one. A visitor must have unlocked all of them.
    pub passwords: Vec<K>,
}

impl<K> Effective<K> {
    fn root() -> Self {
        Self {
            visibility: Visibility::Public,
            secret_of: None,
            passwords: Vec::new(),
        }
    }
}

/// The album tree given to [`effective_visibility`] is inconsistent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError<K> {
    DuplicateAlbum(K),
    UnknownParent { album: K, parent: K },
    Cycle(K),
}

impl<K: std::fmt::Debug> std::fmt::Display for TreeError<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateAlbum(id) => write!(f, "album {id:?} appears twice"),
            Self::UnknownParent { album, parent } => {
                write!(f, "album {album:?} has the unknown parent {parent:?}")
            }
            Self::Cycle(id) => write!(f, "album {id:?} is its own ancestor"),
        }
    }
}

impl<K: std::fmt::Debug> std::error::Error for TreeError<K> {}

/// Computes the effective settings of every album in one pass.
///
/// `albums` must contain every ancestor of every album in it, in any order.
/// Each album is visited a constant number of times, so a listing can call
/// this for thousands of albums at once.
pub fn effective_visibility<K>(
    albums: &[AlbumNode<K>],
) -> Result<HashMap<K, Effective<K>>, TreeError<K>>
where
    K: Copy + Eq + Hash,
{
    let mut by_id: HashMap<K, &AlbumNode<K>> = HashMap::with_capacity(albums.len());
    for album in albums {
        if by_id.insert(album.id, album).is_some() {
            return Err(TreeError::DuplicateAlbum(album.id));
        }
    }

    let mut result: HashMap<K, Effective<K>> = HashMap::with_capacity(albums.len());
    let mut path: Vec<&AlbumNode<K>> = Vec::new();
    let mut on_path: HashSet<K> = HashSet::new();

    for start in albums {
        // Walk up until an album whose result is known, or the top.
        let mut current = Some(start);
        while let Some(album) = current {
            if result.contains_key(&album.id) {
                break;
            }
            if !on_path.insert(album.id) {
                return Err(TreeError::Cycle(album.id));
            }
            path.push(album);
            current = match album.parent {
                None => None,
                Some(parent) => Some(*by_id.get(&parent).ok_or(TreeError::UnknownParent {
                    album: album.id,
                    parent,
                })?),
            };
        }

        // Walk back down, combining each album with its parent's result.
        while let Some(album) = path.pop() {
            let effective = {
                let parent = match album.parent {
                    Some(parent) => &result[&parent],
                    None => &Effective::root(),
                };
                combine(parent, album)
            };
            result.insert(album.id, effective);
        }
        on_path.clear();
    }

    Ok(result)
}

fn combine<K: Copy>(parent: &Effective<K>, album: &AlbumNode<K>) -> Effective<K> {
    let visibility = parent.visibility.max(album.visibility);
    let secret_of = match visibility {
        Visibility::Unlisted if album.visibility == Visibility::Unlisted => Some(album.id),
        Visibility::Unlisted => parent.secret_of,
        Visibility::Public | Visibility::Private => None,
    };
    let mut passwords = parent.passwords.clone();
    if album.has_password {
        passwords.push(album.id);
    }
    Effective {
        visibility,
        secret_of,
        passwords,
    }
}

/// Who is looking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer<U> {
    /// A visitor who isn't signed in.
    Anonymous,
    /// A signed-in user. `admin` is true for admins and the owner.
    User { id: U, admin: bool },
}

/// What the rules need to know about one album, besides its tree position.
#[derive(Debug, Clone, Copy)]
pub struct AlbumAccess<'a, K, U> {
    pub effective: &'a Effective<K>,
    pub owner: U,
    /// The album, or a private ancestor that makes it private, is shared
    /// with the viewer (album sharing, v1). Always false for anonymous viewers.
    pub shared_with_viewer: bool,
}

impl<K, U: PartialEq> AlbumAccess<'_, K, U> {
    /// The viewer manages this album: its owner, or an admin.
    fn managed_by(&self, viewer: &Viewer<U>) -> bool {
        match viewer {
            Viewer::Anonymous => false,
            Viewer::User { id, admin } => *admin || *id == self.owner,
        }
    }

    fn shared_with(&self, viewer: &Viewer<U>) -> bool {
        matches!(viewer, Viewer::User { .. }) && self.shared_with_viewer
    }
}

/// What a request to open an album brings along.
#[derive(Debug, Clone, Copy)]
pub struct OpenRequest<'a, K> {
    /// The secret from the URL (`/a/{slug}~{secret}`), if any.
    pub presented_secret: Option<&'a Secret>,
    /// The stored secret of the album named in [`Effective::secret_of`].
    pub required_secret: Option<&'a Secret>,
    /// Password-protected albums the visitor has unlocked in this session.
    pub unlocked_passwords: &'a [K],
}

/// The answer to "may this viewer open this album?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenDecision<K> {
    Granted,
    /// Show the password page for this album.
    NeedsPassword(K),
    /// Answer exactly like an album that doesn't exist, so the response
    /// doesn't reveal that it does.
    NotFound,
}

/// Decides whether a viewer may open an album.
///
/// Owners and admins open every album without secret or password. Users an
/// album is shared with open it without password. Everyone else needs the
/// right secret for an unlisted album and every password on the path.
pub fn can_open<K, U>(
    album: &AlbumAccess<'_, K, U>,
    viewer: &Viewer<U>,
    request: &OpenRequest<'_, K>,
) -> OpenDecision<K>
where
    K: Copy + PartialEq,
    U: PartialEq,
{
    if album.managed_by(viewer) {
        return OpenDecision::Granted;
    }
    match album.effective.visibility {
        Visibility::Public => {}
        Visibility::Unlisted => {
            let secret_matches = matches!(
                (request.presented_secret, request.required_secret),
                (Some(presented), Some(required)) if presented == required
            );
            if !secret_matches {
                return OpenDecision::NotFound;
            }
        }
        Visibility::Private => {
            return if album.shared_with(viewer) {
                OpenDecision::Granted
            } else {
                OpenDecision::NotFound
            };
        }
    }
    album
        .effective
        .passwords
        .iter()
        .find(|id| !request.unlocked_passwords.contains(id))
        .map_or(OpenDecision::Granted, |&id| OpenDecision::NeedsPassword(id))
}

/// A child album as shown inside its parent, which the viewer has opened.
#[derive(Debug, Clone, Copy)]
pub struct ChildAlbum<K, U> {
    pub id: K,
    /// The child's own level, not its effective one.
    pub visibility: Visibility,
    pub owner: U,
    pub shared_with_viewer: bool,
}

/// Whether a child album appears in its parent's list of albums.
///
/// Children whose own level is public appear. Private children appear to the
/// viewers who may open them. Children whose own level is unlisted never
/// appear, not even inside an unlisted parent: they open only with their own
/// link.
pub fn is_listed_child<K, U: PartialEq>(child: &ChildAlbum<K, U>, viewer: &Viewer<U>) -> bool {
    match child.visibility {
        Visibility::Public => true,
        Visibility::Unlisted => false,
        Visibility::Private => match viewer {
            Viewer::Anonymous => false,
            Viewer::User { id, admin } => *admin || *id == child.owner || child.shared_with_viewer,
        },
    }
}

/// Whether an album may appear in lists that cross albums: the overview,
/// categories, profiles, "most viewed", feeds, sitemaps and their counts.
/// Only public albums do, whoever is looking.
pub fn in_cross_album_lists<K>(effective: &Effective<K>) -> bool {
    effective.visibility == Visibility::Public
}

/// Whether an album may appear in search results.
///
/// Visitors who aren't signed in find public albums. Signed-in users also
/// find their own albums, every private album if they are admins, and private
/// albums shared with them. Other users' unlisted albums never appear, not
/// even for admins.
pub fn in_search<K, U: PartialEq>(album: &AlbumAccess<'_, K, U>, viewer: &Viewer<U>) -> bool {
    match album.effective.visibility {
        Visibility::Public => true,
        Visibility::Unlisted => matches!(viewer, Viewer::User { id, .. } if *id == album.owner),
        Visibility::Private => album.managed_by(viewer) || album.shared_with(viewer),
    }
}

/// Whether an album's content appears in a viewer's search results: the
/// albums of [`in_search`], without those behind a password the viewer
/// would have to type, since search can't ask for it. Owners and admins
/// skip passwords, as when opening the album.
pub fn searchable<K, U: PartialEq>(album: &AlbumAccess<'_, K, U>, viewer: &Viewer<U>) -> bool {
    in_search(album, viewer) && (album.effective.passwords.is_empty() || album.managed_by(viewer))
}

/// Whether a viewer may load a media file (a derivative) of an item.
///
/// For public and unlisted albums the media key in the URL is the secret:
/// whoever has the URL may load the file, and nobody can list or guess keys.
/// Behind a password (`locked`), only visitors who unlocked every password
/// on the album path in their session (`unlocked`) load them, besides owner
/// and admins. Private albums need a signed-in user with access: users they
/// are shared with load their files without the password, as they open the
/// album without it. Items in the trash return nothing to anyone; hidden
/// items (after a removal request) only to the album's owner and admins.
#[allow(clippy::too_many_arguments)]
pub fn can_load_media<U: PartialEq>(
    effective: Visibility,
    locked: bool,
    unlocked: bool,
    trashed: bool,
    hidden: bool,
    owner: &U,
    viewer: &Viewer<U>,
    shared_with_viewer: bool,
) -> bool {
    if trashed {
        return false;
    }
    if let Viewer::User { id, admin } = viewer
        && (*admin || id == owner)
    {
        return true;
    }
    if hidden {
        return false;
    }
    match effective {
        Visibility::Private => matches!(viewer, Viewer::User { .. }) && shared_with_viewer,
        Visibility::Public | Visibility::Unlisted => !locked || unlocked,
    }
}

#[cfg(test)]
mod tests;
