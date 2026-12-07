use proptest::prelude::*;

use super::Visibility::{Private, Public, Unlisted};
use super::*;

const LEVELS: [Visibility; 3] = [Public, Unlisted, Private];

fn node(
    id: u32,
    parent: Option<u32>,
    visibility: Visibility,
    has_password: bool,
) -> AlbumNode<u32> {
    AlbumNode {
        id,
        parent,
        visibility,
        has_password,
    }
}

/// A chain of albums 1 > 2 > 3 with the given levels and password flags.
fn chain(levels: &[Visibility], passwords: &[bool]) -> Vec<AlbumNode<u32>> {
    (0..levels.len())
        .map(|i| {
            let id = i as u32 + 1;
            node(id, (i > 0).then(|| id - 1), levels[i], passwords[i])
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Effective visibility

#[test]
fn examples_from_the_privacy_document() {
    let cases = [
        // A public album inside a private album is private.
        (vec![Private, Public], Private, None),
        // An unlisted album inside a public album stays unlisted.
        (vec![Public, Unlisted], Unlisted, Some(2)),
        // Unlisted only because of an ancestor: opens with the ancestor's secret.
        (vec![Unlisted, Public], Unlisted, Some(1)),
        // Own level unlisted inside an unlisted parent: its own secret.
        (vec![Unlisted, Unlisted], Unlisted, Some(2)),
        // Below two unlisted levels: the nearest one's secret.
        (vec![Unlisted, Unlisted, Public], Unlisted, Some(2)),
        (vec![Unlisted, Private, Public], Private, None),
    ];
    for (levels, visibility, secret_of) in cases {
        let albums = chain(&levels, &vec![false; levels.len()]);
        let result = effective_visibility(&albums).unwrap();
        let last = levels.len() as u32;
        assert_eq!(result[&last].visibility, visibility, "{levels:?}");
        assert_eq!(result[&last].secret_of, secret_of, "{levels:?}");
    }
}

#[test]
fn every_combination_across_three_levels() {
    for a in LEVELS {
        for b in LEVELS {
            for c in LEVELS {
                for password_bits in 0..8u8 {
                    let levels = [a, b, c];
                    let passwords: Vec<bool> =
                        (0..3).map(|i| password_bits & (1 << i) != 0).collect();
                    let result = effective_visibility(&chain(&levels, &passwords)).unwrap();

                    for depth in 0..3 {
                        let path = &levels[..=depth];
                        let id = depth as u32 + 1;
                        let effective = &result[&id];
                        let context = format!("{levels:?} {passwords:?} album {id}");

                        let strictest = *path.iter().max().unwrap();
                        assert_eq!(effective.visibility, strictest, "{context}");

                        let expected_secret = (strictest == Unlisted)
                            .then(|| path.iter().rposition(|&l| l == Unlisted).unwrap() as u32 + 1);
                        assert_eq!(effective.secret_of, expected_secret, "{context}");

                        let expected_passwords: Vec<u32> = (0..=depth)
                            .filter(|&i| passwords[i])
                            .map(|i| i as u32 + 1)
                            .collect();
                        assert_eq!(effective.passwords, expected_passwords, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn inconsistent_trees_are_rejected() {
    let duplicate = [node(1, None, Public, false), node(1, None, Public, false)];
    assert_eq!(
        effective_visibility(&duplicate),
        Err(TreeError::DuplicateAlbum(1))
    );

    let orphan = [node(2, Some(9), Public, false)];
    assert_eq!(
        effective_visibility(&orphan),
        Err(TreeError::UnknownParent {
            album: 2,
            parent: 9
        })
    );

    let cycle = [
        node(1, Some(2), Public, false),
        node(2, Some(1), Public, false),
    ];
    assert!(matches!(
        effective_visibility(&cycle),
        Err(TreeError::Cycle(_))
    ));

    let self_parent = [node(1, Some(1), Public, false)];
    assert_eq!(effective_visibility(&self_parent), Err(TreeError::Cycle(1)));
}

/// A straightforward recursive version of the rules, to compare against.
fn naive(albums: &[AlbumNode<u32>], id: u32) -> Effective<u32> {
    let album = albums.iter().find(|a| a.id == id).unwrap();
    let parent = album.parent.map_or(
        Effective {
            visibility: Public,
            secret_of: None,
            passwords: vec![],
        },
        |p| naive(albums, p),
    );
    let visibility = parent.visibility.max(album.visibility);
    let secret_of = match (visibility, album.visibility) {
        (Unlisted, Unlisted) => Some(id),
        (Unlisted, _) => parent.secret_of,
        _ => None,
    };
    let mut passwords = parent.passwords;
    if album.has_password {
        passwords.push(id);
    }
    Effective {
        visibility,
        secret_of,
        passwords,
    }
}

fn arb_level() -> impl Strategy<Value = Visibility> {
    prop_oneof![Just(Public), Just(Unlisted), Just(Private)]
}

/// Random forests of up to 40 albums, given in random order.
fn arb_forest() -> impl Strategy<Value = Vec<AlbumNode<u32>>> {
    prop::collection::vec(
        (arb_level(), any::<bool>(), any::<prop::sample::Index>()),
        1..40,
    )
    .prop_flat_map(|specs| {
        let albums: Vec<_> = specs
            .iter()
            .enumerate()
            .map(|(i, (level, password, parent))| {
                // Album i's parent is an earlier album, or none.
                let parent = parent.index(i + 1);
                let parent = (parent < i).then_some(parent as u32);
                node(i as u32, parent, *level, *password)
            })
            .collect();
        Just(albums).prop_shuffle()
    })
}

proptest! {
    #[test]
    fn one_pass_matches_the_recursive_rules_in_any_order(albums in arb_forest()) {
        let result = effective_visibility(&albums).unwrap();
        prop_assert_eq!(result.len(), albums.len());
        for album in &albums {
            prop_assert_eq!(&result[&album.id], &naive(&albums, album.id));
        }
    }

    #[test]
    fn a_child_is_never_less_restricted_than_its_parent(albums in arb_forest()) {
        let result = effective_visibility(&albums).unwrap();
        for album in &albums {
            if let Some(parent) = album.parent {
                prop_assert!(result[&album.id].visibility >= result[&parent].visibility);
                prop_assert!(result[&album.id].passwords.starts_with(&result[&parent].passwords));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Opening an album

const OWNER: u32 = 100;
const OTHER: u32 = 200;
const ANON: Viewer<u32> = Viewer::Anonymous;
const OWNER_VIEWER: Viewer<u32> = Viewer::User {
    id: OWNER,
    admin: false,
};
const OTHER_VIEWER: Viewer<u32> = Viewer::User {
    id: OTHER,
    admin: false,
};
const ADMIN: Viewer<u32> = Viewer::User {
    id: 300,
    admin: true,
};

fn effective(visibility: Visibility, passwords: Vec<u32>) -> Effective<u32> {
    Effective {
        visibility,
        secret_of: (visibility == Unlisted).then_some(1),
        passwords,
    }
}

fn access(effective: &Effective<u32>, shared: bool) -> AlbumAccess<'_, u32, u32> {
    AlbumAccess {
        effective,
        owner: OWNER,
        shared_with_viewer: shared,
    }
}

fn secret(s: &str) -> Secret {
    Secret::parse(s).unwrap()
}

#[test]
fn public_albums_open_for_everyone() {
    let e = effective(Public, vec![]);
    let none = OpenRequest {
        presented_secret: None,
        required_secret: None,
        unlocked_passwords: &[],
    };
    for viewer in [ANON, OWNER_VIEWER, OTHER_VIEWER, ADMIN] {
        assert_eq!(
            can_open(&access(&e, false), &viewer, &none),
            OpenDecision::Granted
        );
    }
}

#[test]
fn unlisted_albums_need_the_right_secret() {
    let e = effective(Unlisted, vec![]);
    let right = secret("RightSecret0123456789A");
    let wrong = secret("WrongSecret0123456789A");
    let request = |presented| OpenRequest {
        presented_secret: presented,
        required_secret: Some(&right),
        unlocked_passwords: &[],
    };

    for viewer in [ANON, OTHER_VIEWER] {
        assert_eq!(
            can_open(&access(&e, false), &viewer, &request(None)),
            OpenDecision::NotFound
        );
        assert_eq!(
            can_open(&access(&e, false), &viewer, &request(Some(&wrong))),
            OpenDecision::NotFound
        );
        assert_eq!(
            can_open(&access(&e, false), &viewer, &request(Some(&right))),
            OpenDecision::Granted
        );
    }
    // Owners and admins open it without the link.
    for viewer in [OWNER_VIEWER, ADMIN] {
        assert_eq!(
            can_open(&access(&e, false), &viewer, &request(None)),
            OpenDecision::Granted
        );
    }
}

#[test]
fn an_unlisted_album_without_a_stored_secret_never_opens_by_secret() {
    let e = effective(Unlisted, vec![]);
    let presented = secret("AnySecret0123456789ABC");
    let request = OpenRequest {
        presented_secret: Some(&presented),
        required_secret: None,
        unlocked_passwords: &[],
    };
    assert_eq!(
        can_open(&access(&e, false), &ANON, &request),
        OpenDecision::NotFound
    );
}

#[test]
fn private_albums_open_for_owner_admins_and_shared_users_only() {
    let e = effective(Private, vec![]);
    let s = secret("AnySecret0123456789ABC");
    // A secret doesn't open a private album.
    let request = OpenRequest {
        presented_secret: Some(&s),
        required_secret: Some(&s),
        unlocked_passwords: &[],
    };

    assert_eq!(
        can_open(&access(&e, false), &ANON, &request),
        OpenDecision::NotFound
    );
    assert_eq!(
        can_open(&access(&e, false), &OTHER_VIEWER, &request),
        OpenDecision::NotFound
    );
    assert_eq!(
        can_open(&access(&e, true), &OTHER_VIEWER, &request),
        OpenDecision::Granted
    );
    assert_eq!(
        can_open(&access(&e, false), &OWNER_VIEWER, &request),
        OpenDecision::Granted
    );
    assert_eq!(
        can_open(&access(&e, false), &ADMIN, &request),
        OpenDecision::Granted
    );
    // "Shared" means nothing for a visitor who isn't signed in.
    assert_eq!(
        can_open(&access(&e, true), &ANON, &request),
        OpenDecision::NotFound
    );
}

#[test]
fn every_password_on_the_path_must_be_unlocked() {
    let e = effective(Public, vec![1, 3]);
    let request = |unlocked: &'static [u32]| OpenRequest {
        presented_secret: None,
        required_secret: None,
        unlocked_passwords: unlocked,
    };
    let a = access(&e, false);
    assert_eq!(
        can_open(&a, &ANON, &request(&[])),
        OpenDecision::NeedsPassword(1)
    );
    assert_eq!(
        can_open(&a, &ANON, &request(&[1])),
        OpenDecision::NeedsPassword(3)
    );
    assert_eq!(
        can_open(&a, &ANON, &request(&[3])),
        OpenDecision::NeedsPassword(1)
    );
    assert_eq!(
        can_open(&a, &ANON, &request(&[1, 3])),
        OpenDecision::Granted
    );
    // Signed-in users without access to the album need the password too.
    assert_eq!(
        can_open(&a, &OTHER_VIEWER, &request(&[])),
        OpenDecision::NeedsPassword(1)
    );
    // Owners and admins skip it.
    assert_eq!(
        can_open(&a, &OWNER_VIEWER, &request(&[])),
        OpenDecision::Granted
    );
    assert_eq!(can_open(&a, &ADMIN, &request(&[])), OpenDecision::Granted);
}

#[test]
fn a_password_never_replaces_the_secret() {
    let e = effective(Unlisted, vec![1]);
    let right = secret("RightSecret0123456789A");
    let request = OpenRequest {
        presented_secret: None,
        required_secret: Some(&right),
        unlocked_passwords: &[1],
    };
    assert_eq!(
        can_open(&access(&e, false), &ANON, &request),
        OpenDecision::NotFound
    );

    let request = OpenRequest {
        presented_secret: Some(&right),
        required_secret: Some(&right),
        unlocked_passwords: &[],
    };
    assert_eq!(
        can_open(&access(&e, false), &ANON, &request),
        OpenDecision::NeedsPassword(1)
    );
}

#[test]
fn shared_users_skip_the_password_of_private_albums() {
    let e = effective(Private, vec![1]);
    let request = OpenRequest {
        presented_secret: None,
        required_secret: None,
        unlocked_passwords: &[],
    };
    assert_eq!(
        can_open(&access(&e, true), &OTHER_VIEWER, &request),
        OpenDecision::Granted
    );
}

// ---------------------------------------------------------------------------
// Child albums

fn child(visibility: Visibility, shared: bool) -> ChildAlbum<u32, u32> {
    ChildAlbum {
        id: 2,
        visibility,
        owner: OWNER,
        shared_with_viewer: shared,
    }
}

#[test]
fn public_children_are_listed_for_everyone() {
    for viewer in [ANON, OWNER_VIEWER, OTHER_VIEWER, ADMIN] {
        assert!(is_listed_child(&child(Public, false), &viewer));
    }
}

#[test]
fn unlisted_children_are_never_listed() {
    for viewer in [ANON, OWNER_VIEWER, OTHER_VIEWER, ADMIN] {
        for shared in [false, true] {
            assert!(!is_listed_child(&child(Unlisted, shared), &viewer));
        }
    }
}

#[test]
fn private_children_are_listed_for_those_who_may_open_them() {
    assert!(!is_listed_child(&child(Private, false), &ANON));
    assert!(!is_listed_child(&child(Private, true), &ANON));
    assert!(!is_listed_child(&child(Private, false), &OTHER_VIEWER));
    assert!(is_listed_child(&child(Private, true), &OTHER_VIEWER));
    assert!(is_listed_child(&child(Private, false), &OWNER_VIEWER));
    assert!(is_listed_child(&child(Private, false), &ADMIN));
}

// ---------------------------------------------------------------------------
// Lists across albums and search

#[test]
fn only_public_albums_appear_in_cross_album_lists() {
    assert!(in_cross_album_lists(&effective(Public, vec![])));
    assert!(!in_cross_album_lists(&effective(Unlisted, vec![])));
    assert!(!in_cross_album_lists(&effective(Private, vec![])));
}

#[test]
fn search_follows_the_documented_rules() {
    // (level, shared, viewer, expected)
    let cases = [
        (Public, false, ANON, true),
        (Unlisted, false, ANON, false),
        (Private, false, ANON, false),
        (Private, true, ANON, false),
        // Signed-in users find public albums and their own.
        (Public, false, OTHER_VIEWER, true),
        (Unlisted, false, OWNER_VIEWER, true),
        (Private, false, OWNER_VIEWER, true),
        // Other users' unlisted albums never appear, not even for admins.
        (Unlisted, false, OTHER_VIEWER, false),
        (Unlisted, true, OTHER_VIEWER, false),
        (Unlisted, false, ADMIN, false),
        // Private albums: admins and users they are shared with.
        (Private, false, OTHER_VIEWER, false),
        (Private, true, OTHER_VIEWER, true),
        (Private, false, ADMIN, true),
    ];
    for (level, shared, viewer, expected) in cases {
        let e = effective(level, vec![]);
        assert_eq!(
            in_search(&access(&e, shared), &viewer),
            expected,
            "{level:?} shared={shared} {viewer:?}"
        );
    }
}

#[test]
fn search_leaves_out_albums_behind_a_password_unless_managed() {
    for level in LEVELS {
        for shared in [false, true] {
            for viewer in [ANON, OWNER_VIEWER, OTHER_VIEWER, ADMIN] {
                let open = effective(level, vec![]);
                let locked = effective(level, vec![1]);
                assert_eq!(
                    searchable(&access(&open, shared), &viewer),
                    in_search(&access(&open, shared), &viewer),
                    "{level:?} {viewer:?}"
                );
                let managed = matches!(viewer, Viewer::User { id: OWNER, .. })
                    || matches!(viewer, Viewer::User { admin: true, .. });
                assert_eq!(
                    searchable(&access(&locked, shared), &viewer),
                    in_search(&access(&locked, shared), &viewer) && managed,
                    "locked {level:?} {viewer:?}"
                );
            }
        }
    }
}

proptest! {
    #[test]
    fn anonymous_visitors_never_find_or_list_anything_but_public(
        level in arb_level(),
        shared in any::<bool>(),
    ) {
        let e = effective(level, vec![]);
        if level != Public {
            prop_assert!(!in_search(&access(&e, shared), &ANON));
            prop_assert!(!in_cross_album_lists(&e));
            prop_assert!(!is_listed_child(&child(level, shared), &ANON));
        }
    }
}

// ---------------------------------------------------------------------------
// Media files

#[test]
fn media_files_follow_the_album_and_the_trash() {
    // (level, locked, unlocked, trashed, hidden, viewer, shared, expected)
    let cases = [
        (Public, false, false, false, false, ANON, false, true),
        (Unlisted, false, false, false, false, ANON, false, true),
        (Private, false, false, false, false, ANON, false, false),
        (Private, false, false, false, false, ANON, true, false),
        (
            Private,
            false,
            false,
            false,
            false,
            OTHER_VIEWER,
            false,
            false,
        ),
        (
            Private,
            false,
            false,
            false,
            false,
            OTHER_VIEWER,
            true,
            true,
        ),
        (
            Private,
            false,
            false,
            false,
            false,
            OWNER_VIEWER,
            false,
            true,
        ),
        (Private, false, false, false, false, ADMIN, false, true),
        // A password keeps files to owner and admins, and to visitors who
        // unlocked it in their session.
        (Public, true, false, false, false, ANON, false, false),
        (Public, true, false, false, false, OTHER_VIEWER, true, false),
        (Public, true, false, false, false, OWNER_VIEWER, false, true),
        (Public, true, true, false, false, ANON, false, true),
        (Unlisted, true, true, false, false, ANON, false, true),
        (
            Unlisted,
            true,
            false,
            false,
            false,
            OTHER_VIEWER,
            false,
            false,
        ),
        // Unlocking never opens a private album or the trash.
        (Private, true, true, false, false, ANON, false, false),
        (Public, true, true, true, false, ANON, false, false),
        // Shared users open private albums without the password, and load
        // their files too.
        (Private, true, false, false, false, OTHER_VIEWER, true, true),
        (
            Private,
            true,
            false,
            false,
            false,
            OTHER_VIEWER,
            false,
            false,
        ),
        (Private, true, false, false, false, ANON, true, false),
        (
            Private,
            false,
            false,
            true,
            false,
            OTHER_VIEWER,
            true,
            false,
        ),
        // The trash serves nobody, not even the owner.
        (Public, false, false, true, false, ANON, false, false),
        (
            Public,
            false,
            false,
            true,
            false,
            OWNER_VIEWER,
            false,
            false,
        ),
        (Private, false, false, true, false, ADMIN, false, false),
        // A hidden item serves only its album's owner and admins.
        (Public, false, false, false, true, ANON, false, false),
        (Unlisted, false, false, false, true, ANON, false, false),
        (
            Private,
            false,
            false,
            false,
            true,
            OTHER_VIEWER,
            true,
            false,
        ),
        (Public, true, true, false, true, ANON, false, false),
        (Public, false, false, false, true, OWNER_VIEWER, false, true),
        (Private, false, false, false, true, ADMIN, false, true),
    ];
    for (level, locked, unlocked, trashed, hidden, viewer, shared, expected) in cases {
        assert_eq!(
            can_load_media(
                level, locked, unlocked, trashed, hidden, &OWNER, &viewer, shared
            ),
            expected,
            "{level:?} locked={locked} unlocked={unlocked} trashed={trashed} hidden={hidden} {viewer:?} shared={shared}"
        );
    }
}
