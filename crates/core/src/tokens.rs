//! API tokens for integrations (#20): what a token looks like and what its
//! scopes allow.
//!
//! A token acts for its user and never has more rights than they have: the
//! usual permission checks run with the user's current role. Scopes limit
//! it further to the routes a tool needs. A route that names no scope
//! doesn't accept tokens at all.

use std::fmt;
use std::str::FromStr;

/// Every token starts with this, so tokens are easy to spot in logs and
/// secret scanners.
pub const PREFIX: &str = "lsh_";

/// Characters after [`PREFIX`]: 43 base62 characters, about 256 bits.
pub const SECRET_LENGTH: usize = 43;

/// A new token from a cryptographically secure random generator.
pub fn generate(rng: &mut impl rand_core::CryptoRng) -> String {
    let secret = crate::ids::random_base62::<SECRET_LENGTH>(rng);
    let mut token = String::with_capacity(PREFIX.len() + SECRET_LENGTH);
    token.push_str(PREFIX);
    token.extend(secret.iter().map(|&b| char::from(b)));
    token
}

/// Whether `value` has the shape of a token. Says nothing about whether it
/// exists.
pub fn looks_like_token(value: &str) -> bool {
    value.strip_prefix(PREFIX).is_some_and(|secret| {
        secret.len() == SECRET_LENGTH && secret.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// What a token may be used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Read albums, photos and videos the user may see, and search.
    AlbumsRead,
    /// Create, edit, move and trash albums, photos and videos the user may
    /// change, and share albums.
    AlbumsWrite,
    /// Upload photos and videos into albums the user may add to.
    MediaUpload,
    /// Download originals unchanged, with all their metadata, from the
    /// user's own albums (all albums for admins), whatever the album's
    /// download and metadata settings.
    MediaOriginals,
}

impl Scope {
    pub const ALL: [Self; 4] = [
        Self::AlbumsRead,
        Self::AlbumsWrite,
        Self::MediaUpload,
        Self::MediaOriginals,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AlbumsRead => "albums:read",
            Self::AlbumsWrite => "albums:write",
            Self::MediaUpload => "media:upload",
            Self::MediaOriginals => "media:originals",
        }
    }
}

impl FromStr for Scope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|scope| scope.as_str() == s)
            .ok_or_else(|| format!("unknown scope {s:?}"))
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a token with `granted` scopes may call a route that accepts
/// tokens with any of `accepted`. An empty `accepted` means the route takes
/// no tokens.
pub fn allows(granted: &[Scope], accepted: &[Scope]) -> bool {
    accepted.iter().any(|scope| granted.contains(scope))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_random_and_recognisable() {
        let mut rng = rand::rng();
        let a = generate(&mut rng);
        assert!(a.starts_with("lsh_"));
        assert_eq!(a.len(), 4 + 43);
        assert!(looks_like_token(&a));
        assert_ne!(a, generate(&mut rng));
        for wrong in [
            "",
            "lsh_",
            "lsh_short",
            "abc_0123456789012345678901234567890123456789012",
        ] {
            assert!(!looks_like_token(wrong), "{wrong}");
        }
        let mut with_dash = a.clone();
        with_dash.replace_range(10..11, "-");
        assert!(!looks_like_token(&with_dash));
    }

    #[test]
    fn scopes_round_trip_and_allow_only_what_they_name() {
        for scope in Scope::ALL {
            assert_eq!(scope.as_str().parse::<Scope>(), Ok(scope));
        }
        assert!("admin".parse::<Scope>().is_err());
        use Scope::*;
        assert!(allows(&[AlbumsRead], &[AlbumsRead]));
        assert!(allows(&[AlbumsRead, MediaUpload], &[MediaUpload]));
        assert!(!allows(&[AlbumsRead], &[AlbumsWrite]));
        assert!(
            !allows(&Scope::ALL, &[]),
            "routes without scopes take no tokens"
        );
        assert!(!allows(&[], &[AlbumsRead]));
    }
}
