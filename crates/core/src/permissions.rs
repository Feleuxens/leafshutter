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

/// What the rules need to know about the album being changed.
#[derive(Debug, Clone, Copy)]
pub struct AlbumFacts<'a, K, U> {
    pub effective: &'a Effective<K>,
    pub owner: U,
    /// Shared with the actor (album sharing, v1).
    pub shared_with_actor: bool,
}

pub fn check_album<K, U>(
    actor: Option<&Actor<U>>,
    action: AlbumAction,
    album: &AlbumFacts<'_, K, U>,
) -> Decision
where
    U: PartialEq,
{
    let _ = action; // Every album action follows the same rules for now.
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
    // A user who can see the album learns they may not change it; anyone
    // else gets the same answer as for an album that doesn't exist.
    let can_see = match album.effective.visibility {
        Visibility::Public => true,
        Visibility::Unlisted => actor.id == album.owner,
        Visibility::Private => actor.id == album.owner || album.shared_with_actor,
    };
    if can_see {
        Decision::Forbidden
    } else {
        Decision::NotFound
    }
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

    /// The expected decision, written out case by case from the issue.
    fn expected(role: Option<Role>, owns: bool, shared: bool, visibility: Visibility) -> Decision {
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
            (Some(_), false, Private) if shared => Forbidden,
            (Some(_), false, Private) => NotFound,
        }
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
                    for shared in [false, true] {
                        let actor = role.map(|role| Actor {
                            id: if owns { ALBUM_OWNER } else { OTHER },
                            role,
                        });
                        let album = AlbumFacts {
                            effective: &effective,
                            owner: ALBUM_OWNER,
                            shared_with_actor: shared && role.is_some(),
                        };
                        for action in AlbumAction::ALL {
                            assert_eq!(
                                check_album(actor.as_ref(), action, &album),
                                expected(
                                    role,
                                    owns && role.is_some(),
                                    shared && role.is_some(),
                                    visibility
                                ),
                                "{role:?} owns={owns} shared={shared} {visibility:?} {action:?}"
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
}
