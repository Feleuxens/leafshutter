//! What each role may do. Every server route asks these functions before it
//! reads or changes a resource, so the rules live in one place.
//!
//! | Role | May |
//! |---|---|
//! | Owner | Everything, including instance settings and handing over ownership |
//! | Admin | Everything except handing over ownership; manages users and invites |
//! | Editor | Creates albums and manages their own albums and photos |
//! | Viewer | Signs in and sees what is shared with them; changes nothing |
//!
//! Seeing an album is decided by [`crate::visibility`]; [`viewer`] turns a
//! signed-in user into the viewer those rules expect.
//!
//! An album's owner (or an admin) can share a private album with other
//! users, as viewer or editor ([`ShareRole`]). A share covers the album's
//! child albums too, unless a child is shared with the same user itself:
//! the nearest share on the album path decides ([`effective_share`]).
//! Shares count only while the album is effectively private. Shared viewers
//! see the album; shared editors also upload and edit its photos and
//! videos, if their own role lets them change anything (editor or above).
//! Neither changes the album's settings, visibility or sharing, nor deletes
//! it.

use std::fmt;
use std::str::FromStr;

use crate::visibility::{Effective, Viewer, Visibility};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Viewer,
    Editor,
    Admin,
    Owner,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::Viewer, Self::Editor, Self::Admin, Self::Owner];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
            Self::Admin => "admin",
            Self::Owner => "owner",
        }
    }

    /// Admins and the owner manage the whole instance.
    pub fn is_admin(self) -> bool {
        matches!(self, Self::Admin | Self::Owner)
    }
}

impl FromStr for Role {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|r| r.as_str() == s)
            .ok_or_else(|| format!("unknown role {s:?}"))
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A signed-in user acting on the instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actor<U> {
    pub id: U,
    pub role: Role,
}

/// The viewer the visibility rules expect for a request.
pub fn viewer<U: Copy>(actor: Option<&Actor<U>>) -> Viewer<U> {
    match actor {
        None => Viewer::Anonymous,
        Some(actor) => Viewer::User {
            id: actor.id,
            admin: actor.role.is_admin(),
        },
    }
}

/// The answer to "may this actor do this?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Not signed in: sign in first (401).
    SignIn,
    /// Signed in, but not allowed (403).
    Forbidden,
    /// Not allowed, and not allowed to know the resource exists (404).
    NotFound,
}

/// Actions on the instance as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstanceAction {
    /// Sessions, password and profile of the signed-in user.
    ManageOwnAccount,
    CreateAlbum,
    ManageUsers,
    ManageSettings,
    /// Background jobs: list, retry and discard failed ones.
    ManageJobs,
    /// Redirects from old URLs: list and delete.
    ManageRedirects,
    TransferOwnership,
}

impl InstanceAction {
    pub const ALL: [Self; 7] = [
        Self::ManageOwnAccount,
        Self::CreateAlbum,
        Self::ManageUsers,
        Self::ManageSettings,
        Self::ManageJobs,
        Self::ManageRedirects,
        Self::TransferOwnership,
    ];
}

pub fn check_instance<U>(actor: Option<&Actor<U>>, action: InstanceAction) -> Decision {
    use InstanceAction::*;
    let Some(actor) = actor else {
        return Decision::SignIn;
    };
    let allowed = match action {
        ManageOwnAccount => true,
        CreateAlbum => actor.role >= Role::Editor,
        ManageUsers | ManageSettings | ManageJobs | ManageRedirects => actor.role.is_admin(),
        TransferOwnership => actor.role == Role::Owner,
    };
    if allowed {
        Decision::Allow
    } else {
        Decision::Forbidden
    }
}

/// Whether `actor` may invite someone with `role`: admins and the owner,
/// never above their own role, and never as owner (ownership is handed
/// over, not invited).
pub fn may_invite(actor: Role, role: Role) -> bool {
    actor.is_admin() && role != Role::Owner && role <= actor
}

/// Whether `actor` may change another user (role, deactivation, password
/// reset link): only users below their own role.
pub fn may_manage(actor: Role, target: Role) -> bool {
    actor.is_admin() && target < actor
}

/// Whether `actor` may give someone `role`: only roles below their own.
pub fn may_assign(actor: Role, role: Role) -> bool {
    actor.is_admin() && role < actor
}

/// Actions that change one album or its photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlbumAction {
    /// Title, description, visibility, password and other settings.
    Edit,
    /// Upload, edit, move and remove photos and videos.
    ManageMedia,
    Delete,
}

impl AlbumAction {
    pub const ALL: [Self; 3] = [Self::Edit, Self::ManageMedia, Self::Delete];
}

/// What a user an album is shared with may do there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShareRole {
    /// Sees the album and its photos.
    Viewer,
    /// Also uploads, edits, moves and removes photos and videos.
    Editor,
}

impl ShareRole {
    pub const ALL: [Self; 2] = [Self::Viewer, Self::Editor];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
        }
    }
}

impl FromStr for ShareRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|r| r.as_str() == s)
            .ok_or_else(|| format!("unknown share role {s:?}"))
    }
}

/// The share that applies to an album for one user: the nearest one on the
/// album path. `path` lists the album first, then its ancestors upwards;
/// `share_of` gives the user's own share of one album, if any.
pub fn effective_share<K>(
    path: impl IntoIterator<Item = K>,
    share_of: impl Fn(&K) -> Option<ShareRole>,
) -> Option<ShareRole> {
    path.into_iter().find_map(|album| share_of(&album))
}

/// What the rules need to know about the album being changed.
#[derive(Debug, Clone, Copy)]
pub struct AlbumFacts<'a, K, U> {
    pub effective: &'a Effective<K>,
    pub owner: U,
    /// The share that applies to the actor ([`effective_share`]), if any.
    pub share: Option<ShareRole>,
}

impl<K, U> AlbumFacts<'_, K, U> {
    /// The actor's share, while it counts: only in private albums.
    fn active_share(&self) -> Option<ShareRole> {
        self.share
            .filter(|_| self.effective.visibility == Visibility::Private)
    }
}

pub fn check_album<K, U>(
    actor: Option<&Actor<U>>,
    action: AlbumAction,
    album: &AlbumFacts<'_, K, U>,
) -> Decision
where
    U: PartialEq,
{
    let visible = album.effective.visibility == Visibility::Public;
    let Some(actor) = actor else {
        // Visitors who aren't signed in may learn that a public album
        // exists, nothing more.
        return if visible {
            Decision::SignIn
        } else {
            Decision::NotFound
        };
    };
    if actor.role.is_admin() || (actor.role >= Role::Editor && actor.id == album.owner) {
        return Decision::Allow;
    }
    let share = album.active_share();
    if action == AlbumAction::ManageMedia
        && share == Some(ShareRole::Editor)
        && actor.role >= Role::Editor
    {
        return Decision::Allow;
    }
    // A user who can see the album learns they may not change it; anyone
    // else gets the same answer as for an album that doesn't exist.
    let can_see = match album.effective.visibility {
        Visibility::Public => true,
        Visibility::Unlisted => actor.id == album.owner,
        Visibility::Private => actor.id == album.owner || share.is_some(),
    };
    if can_see {
        Decision::Forbidden
    } else {
        Decision::NotFound
    }
}

/// Photos and videos without an album belong to their owner alone. Only
/// the owner (while an editor or above) and admins see and change them;
/// nobody else learns they exist, so every other answer is 404. Their files
/// load under the rules of a private album that is shared with nobody
/// ([`UNFILED_VISIBILITY`]).
pub fn check_unfiled<U: PartialEq>(actor: Option<&Actor<U>>, owner: &U) -> Decision {
    let Some(actor) = actor else {
        return Decision::NotFound;
    };
    if actor.role.is_admin() || (actor.role >= Role::Editor && actor.id == *owner) {
        Decision::Allow
    } else {
        Decision::NotFound
    }
}

/// Who may download an original unchanged, with every metadata field the
/// album hides: the owner of its album (of the item itself when it has no
/// album) while an editor or above, and admins. These are the people who
/// already get the originals as stored in a data export. Album editors and
/// viewers don't: they would see fields, such as the GPS position, that
/// the album keeps from them. Everyone else gets 404.
pub fn check_original<U: PartialEq>(actor: Option<&Actor<U>>, album_owner: &U) -> Decision {
    check_unfiled(actor, album_owner)
}

/// The visibility of an item without an album: private, with no album path,
/// no password and no shares.
pub const UNFILED_VISIBILITY: Visibility = Visibility::Private;

/// Who handles a removal request for a photo (#90): admins always; the
/// owner of the photo's album too, when the site lets album owners handle
/// requests for their own albums. `album_owner` is `None` once the album is
/// gone.
pub fn may_handle_removal<U: PartialEq>(
    actor: &Actor<U>,
    album_owner: Option<&U>,
    album_owners_allowed: bool,
) -> bool {
    actor.role.is_admin()
        || (album_owners_allowed && actor.role != Role::Viewer && album_owner == Some(&actor.id))
}

/// Whether a user sees the removal requests page at all: admins, and
/// editors while album owners handle their requests.
pub fn handles_removals(role: Role, album_owners_allowed: bool) -> bool {
    role.is_admin() || (album_owners_allowed && role == Role::Editor)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inviting_and_managing_users_stays_below_the_actor() {
        use super::*;
        use Role::*;
        assert!(may_invite(Admin, Admin) && may_invite(Admin, Editor) && may_invite(Owner, Admin));
        assert!(
            !may_invite(Admin, Owner) && !may_invite(Owner, Owner) && !may_invite(Editor, Viewer)
        );
        assert!(may_manage(Owner, Admin) && may_manage(Admin, Editor) && may_manage(Admin, Viewer));
        assert!(
            !may_manage(Admin, Admin) && !may_manage(Admin, Owner) && !may_manage(Editor, Viewer)
        );
        assert!(may_assign(Owner, Admin) && may_assign(Admin, Editor));
        assert!(
            !may_assign(Admin, Admin) && !may_assign(Owner, Owner) && !may_assign(Editor, Viewer)
        );
    }

    #[test]
    fn only_album_owners_and_admins_get_originals_unchanged() {
        use super::*;
        let album_owner = 1;
        let as_role = |id, role| Actor { id, role };
        assert_eq!(check_original(None, &album_owner), Decision::NotFound);
        assert_eq!(
            check_original(Some(&as_role(1, Role::Editor)), &album_owner),
            Decision::Allow
        );
        assert_eq!(
            check_original(Some(&as_role(2, Role::Admin)), &album_owner),
            Decision::Allow
        );
        // Another editor, for example one the album is shared with.
        assert_eq!(
            check_original(Some(&as_role(2, Role::Editor)), &album_owner),
            Decision::NotFound
        );
        assert_eq!(
            check_original(Some(&as_role(1, Role::Viewer)), &album_owner),
            Decision::NotFound
        );
    }

    #[test]
    fn items_without_an_album_belong_to_their_owner_and_admins() {
        use super::*;
        let owner = 1;
        let as_role = |id, role| Actor { id, role };
        assert_eq!(check_unfiled(None, &owner), Decision::NotFound);
        assert_eq!(
            check_unfiled(Some(&as_role(1, Role::Editor)), &owner),
            Decision::Allow
        );
        assert_eq!(
            check_unfiled(Some(&as_role(2, Role::Admin)), &owner),
            Decision::Allow
        );
        assert_eq!(
            check_unfiled(Some(&as_role(2, Role::Owner)), &owner),
            Decision::Allow
        );
        assert_eq!(
            check_unfiled(Some(&as_role(2, Role::Editor)), &owner),
            Decision::NotFound
        );
        // A former editor, now a viewer, no longer manages them.
        assert_eq!(
            check_unfiled(Some(&as_role(1, Role::Viewer)), &owner),
            Decision::NotFound
        );
        // Their files: owner and admins only, never anyone else, shared or not.
        let load = |viewer: &Viewer<i32>, shared| {
            crate::visibility::can_load_media(
                UNFILED_VISIBILITY,
                false,
                false,
                false,
                false,
                &owner,
                viewer,
                shared,
            )
        };
        assert!(load(
            &Viewer::User {
                id: 1,
                admin: false
            },
            false
        ));
        assert!(load(&Viewer::User { id: 2, admin: true }, false));
        assert!(!load(
            &Viewer::User {
                id: 2,
                admin: false
            },
            false
        ));
        assert!(!load(&Viewer::Anonymous, false));
    }

    use super::*;
    use crate::visibility::{AlbumAccess, OpenDecision, OpenRequest, can_open};

    const ALBUM_OWNER: u32 = 1;
    const OTHER: u32 = 2;

    fn effective(visibility: Visibility) -> Effective<u32> {
        Effective {
            visibility,
            secret_of: (visibility == Visibility::Unlisted).then_some(10),
            passwords: vec![],
        }
    }

    #[test]
    fn roles_round_trip_and_unknown_roles_are_rejected() {
        for role in Role::ALL {
            assert_eq!(role.as_str().parse::<Role>(), Ok(role));
        }
        assert!("superuser".parse::<Role>().is_err());
    }

    #[test]
    fn instance_actions_for_every_role() {
        use Decision::*;
        use InstanceAction::*;
        // (action, viewer, editor, admin, owner)
        let table = [
            (ManageOwnAccount, Allow, Allow, Allow, Allow),
            (CreateAlbum, Forbidden, Allow, Allow, Allow),
            (ManageUsers, Forbidden, Forbidden, Allow, Allow),
            (ManageSettings, Forbidden, Forbidden, Allow, Allow),
            (ManageJobs, Forbidden, Forbidden, Allow, Allow),
            (ManageRedirects, Forbidden, Forbidden, Allow, Allow),
            (TransferOwnership, Forbidden, Forbidden, Forbidden, Allow),
        ];
        assert_eq!(
            table.len(),
            InstanceAction::ALL.len(),
            "every action is in the table"
        );
        for (action, viewer, editor, admin, owner) in table {
            for (role, expected) in [
                (Role::Viewer, viewer),
                (Role::Editor, editor),
                (Role::Admin, admin),
                (Role::Owner, owner),
            ] {
                let actor = Actor { id: OTHER, role };
                assert_eq!(
                    check_instance(Some(&actor), action),
                    expected,
                    "{role} {action:?}"
                );
            }
            assert_eq!(
                check_instance::<u32>(None, action),
                SignIn,
                "anonymous {action:?}"
            );
        }
    }

    /// The expected decision, written out case by case from the issues.
    fn expected(
        role: Option<Role>,
        owns: bool,
        share: Option<ShareRole>,
        visibility: Visibility,
        action: AlbumAction,
    ) -> Decision {
        use Decision::*;
        use Visibility::*;
        match (role, owns, visibility) {
            (None, _, Public) => SignIn,
            (None, _, _) => NotFound,
            (Some(Role::Admin | Role::Owner), _, _) => Allow,
            (Some(Role::Editor), true, _) => Allow,
            // Viewers change nothing, not even albums assigned to them.
            (Some(Role::Viewer), true, _) => Forbidden,
            (Some(_), false, Public) => Forbidden,
            (Some(_), false, Unlisted) => NotFound,
            // Shared editors manage photos, if their role lets them change
            // anything; settings, sharing and deleting stay with the owner.
            (Some(Role::Editor), false, Private)
                if share == Some(ShareRole::Editor) && action == AlbumAction::ManageMedia =>
            {
                Allow
            }
            (Some(_), false, Private) if share.is_some() => Forbidden,
            (Some(_), false, Private) => NotFound,
        }
    }

    #[test]
    fn the_nearest_share_on_the_path_applies() {
        use std::collections::HashMap;
        // Album 3 inside 2 inside 1.
        let shares = HashMap::from([(1, ShareRole::Viewer), (3, ShareRole::Editor)]);
        let share_of = |id: &u32| shares.get(id).copied();
        assert_eq!(
            effective_share([3, 2, 1], share_of),
            Some(ShareRole::Editor)
        );
        assert_eq!(effective_share([2, 1], share_of), Some(ShareRole::Viewer));
        assert_eq!(effective_share([4], share_of), None);
        assert_eq!(effective_share(Vec::<u32>::new(), share_of), None);
    }

    #[test]
    fn share_roles_round_trip() {
        for role in ShareRole::ALL {
            assert_eq!(role.as_str().parse::<ShareRole>(), Ok(role));
        }
        assert!("owner".parse::<ShareRole>().is_err());
    }

    #[test]
    fn album_actions_for_every_role_visibility_and_ownership() {
        for visibility in [
            Visibility::Public,
            Visibility::Unlisted,
            Visibility::Private,
        ] {
            let effective = effective(visibility);
            for role in [
                None,
                Some(Role::Viewer),
                Some(Role::Editor),
                Some(Role::Admin),
                Some(Role::Owner),
            ] {
                for owns in [false, true] {
                    for share in [None, Some(ShareRole::Viewer), Some(ShareRole::Editor)] {
                        let actor = role.map(|role| Actor {
                            id: if owns { ALBUM_OWNER } else { OTHER },
                            role,
                        });
                        let share = share.filter(|_| role.is_some());
                        let album = AlbumFacts {
                            effective: &effective,
                            owner: ALBUM_OWNER,
                            share,
                        };
                        for action in AlbumAction::ALL {
                            assert_eq!(
                                check_album(actor.as_ref(), action, &album),
                                expected(role, owns && role.is_some(), share, visibility, action),
                                "{role:?} owns={owns} share={share:?} {visibility:?} {action:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn private_albums_open_for_owner_and_admins_but_not_other_roles() {
        let e = effective(Visibility::Private);
        let request = OpenRequest {
            presented_secret: None,
            required_secret: None,
            unlocked_passwords: &[],
        };
        let access = AlbumAccess {
            effective: &e,
            owner: ALBUM_OWNER,
            shared_with_viewer: false,
        };
        let open = |actor: Option<Actor<u32>>| can_open(&access, &viewer(actor.as_ref()), &request);

        assert_eq!(open(None), OpenDecision::NotFound);
        assert_eq!(
            open(Some(Actor {
                id: ALBUM_OWNER,
                role: Role::Editor
            })),
            OpenDecision::Granted
        );
        for role in [Role::Viewer, Role::Editor] {
            assert_eq!(
                open(Some(Actor { id: OTHER, role })),
                OpenDecision::NotFound,
                "{role}"
            );
        }
        for role in [Role::Admin, Role::Owner] {
            assert_eq!(
                open(Some(Actor { id: OTHER, role })),
                OpenDecision::Granted,
                "{role}"
            );
        }
    }

    #[test]
    fn removal_requests_go_to_admins_and_optionally_album_owners() {
        let editor = Actor {
            id: 1,
            role: Role::Editor,
        };
        let admin = Actor {
            id: 2,
            role: Role::Admin,
        };
        let viewer = Actor {
            id: 3,
            role: Role::Viewer,
        };
        for allowed in [false, true] {
            assert!(may_handle_removal(&admin, Some(&1), allowed));
            assert!(may_handle_removal(&admin, None, allowed));
            assert!(!may_handle_removal(&editor, Some(&9), allowed));
            assert!(!may_handle_removal(&viewer, Some(&3), allowed));
            assert!(!may_handle_removal(&editor, None, allowed));
        }
        assert!(!may_handle_removal(&editor, Some(&1), false));
        assert!(may_handle_removal(&editor, Some(&1), true));
        assert!(handles_removals(Role::Owner, false));
        assert!(!handles_removals(Role::Editor, false));
        assert!(handles_removals(Role::Editor, true));
        assert!(!handles_removals(Role::Viewer, true));
    }
}
