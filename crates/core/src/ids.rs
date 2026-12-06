//! The four kinds of identifiers and how they are made.
//!
//! | Kind | Format | Used for |
//! |---|---|---|
//! | [`InternalId`] | UUIDv7 | Primary keys, never in URLs |
//! | [`ShortId`] | 10 random base62 characters | Photo pages, where the server checks access |
//! | [`Secret`] | 22 random base62 characters (~131 bits) | Unlisted links, media keys |
//! | [`Slug`](crate::slug::Slug) | readable, flat | Album URLs |
//!
//! Short IDs and secrets are drawn from a cryptographically secure random
//! generator that the caller passes in. The [`CryptoRng`] bound makes a weak
//! generator a compile error. Nothing here derives them from an ID, a time or
//! a counter.

use std::fmt;
use std::str::FromStr;

use rand_core::CryptoRng;
use uuid::Uuid;

/// Digits, then upper case, then lower case letters.
const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Largest multiple of 62 that fits in a byte. Bytes at or above it are
/// discarded, so every character is equally likely.
const UNBIASED_LIMIT: u8 = 62 * 4;

pub(crate) fn random_base62<const N: usize>(rng: &mut impl CryptoRng) -> [u8; N] {
    let mut out = [0u8; N];
    let mut filled = 0;
    let mut buffer = [0u8; 32];
    while filled < N {
        rng.fill_bytes(&mut buffer);
        for &byte in &buffer {
            if byte < UNBIASED_LIMIT {
                out[filled] = BASE62[usize::from(byte % 62)];
                filled += 1;
                if filled == N {
                    break;
                }
            }
        }
    }
    out
}

fn parse_base62<const N: usize>(input: &str) -> Result<[u8; N], IdError> {
    let bytes = input.as_bytes();
    if bytes.len() != N {
        return Err(IdError::Length {
            expected: N,
            found: bytes.len(),
        });
    }
    if !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return Err(IdError::Alphabet);
    }
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    Ok(out)
}

/// Why a string is not a valid short ID or secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    Length { expected: usize, found: usize },
    Alphabet,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length { expected, found } => {
                write!(f, "expected {expected} characters, found {found}")
            }
            Self::Alphabet => f.write_str("only the characters 0-9, A-Z and a-z are allowed"),
        }
    }
}

impl std::error::Error for IdError {}

/// Primary key of a database row. Internal only: it starts with a timestamp,
/// so it must never appear in a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InternalId(Uuid);

impl InternalId {
    /// A new UUIDv7 from the current time (milliseconds since the Unix epoch)
    /// and random bits from `rng`.
    pub fn new_v7(unix_millis: u64, rng: &mut impl CryptoRng) -> Self {
        let mut random = [0u8; 10];
        rng.fill_bytes(&mut random);
        Self(uuid::Builder::from_unix_timestamp_millis(unix_millis, &random).into_uuid())
    }

    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    pub const fn as_uuid(&self) -> &Uuid {
        &self.0
    }
}

impl fmt::Display for InternalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Public ID of a photo or video, used in photo page URLs. Guessing one gets
/// nothing, because the server checks access on every request.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShortId([u8; Self::LEN]);

impl ShortId {
    pub const LEN: usize = 10;

    pub fn generate(rng: &mut impl CryptoRng) -> Self {
        Self(random_base62(rng))
    }

    pub fn parse(input: &str) -> Result<Self, IdError> {
        parse_base62(input).map(Self)
    }

    pub fn as_str(&self) -> &str {
        // Only ASCII alphanumerics are ever stored.
        std::str::from_utf8(&self.0).expect("short IDs are ASCII")
    }
}

impl FromStr for ShortId {
    type Err = IdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for ShortId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for ShortId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ShortId({})", self.as_str())
    }
}

/// A secret in a URL: an unlisted link or a media key. Anyone who knows it
/// gets access, so it is long enough that it cannot be guessed.
///
/// `Debug` hides the value so secrets don't end up in logs, and comparison
/// takes the same time whether or not the values match.
#[derive(Clone, Copy)]
pub struct Secret([u8; Self::LEN]);

impl Secret {
    pub const LEN: usize = 22;

    pub fn generate(rng: &mut impl CryptoRng) -> Self {
        Self(random_base62(rng))
    }

    pub fn parse(input: &str) -> Result<Self, IdError> {
        parse_base62(input).map(Self)
    }

    /// The value, for building a URL or storing it. Never log it.
    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.0).expect("secrets are ASCII")
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        // Constant time: no early exit on the first differing byte.
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

impl Eq for Secret {}

impl FromStr for Secret {
    type Err = IdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn short_ids_and_secrets_have_the_right_length_and_alphabet() {
        let mut rng = rand::rng();
        for _ in 0..1_000 {
            let short = ShortId::generate(&mut rng);
            assert_eq!(short.as_str().len(), 10);
            assert!(short.as_str().bytes().all(|b| b.is_ascii_alphanumeric()));

            let secret = Secret::generate(&mut rng);
            assert_eq!(secret.expose().len(), 22);
            assert!(secret.expose().bytes().all(|b| b.is_ascii_alphanumeric()));
        }
    }

    #[test]
    fn no_two_of_100_000_collide() {
        let mut rng = rand::rng();
        let shorts: HashSet<_> = (0..100_000).map(|_| ShortId::generate(&mut rng)).collect();
        assert_eq!(shorts.len(), 100_000);
        let secrets: HashSet<_> = (0..100_000)
            .map(|_| Secret::generate(&mut rng).expose().to_owned())
            .collect();
        assert_eq!(secrets.len(), 100_000);
    }

    #[test]
    fn every_character_is_used() {
        let mut rng = rand::rng();
        let seen: HashSet<u8> = (0..2_000)
            .flat_map(|_| Secret::generate(&mut rng).0)
            .collect();
        assert_eq!(seen.len(), 62);
    }

    #[test]
    fn secrets_never_appear_in_debug_output() {
        let secret = Secret::generate(&mut rand::rng());
        let debug = format!("{secret:?}");
        assert!(!debug.contains(secret.expose()));
    }

    #[test]
    fn secrets_compare_by_value() {
        let a = Secret::parse("abcdefghijABCDEFGHIJ01").unwrap();
        assert_eq!(a, Secret::parse("abcdefghijABCDEFGHIJ01").unwrap());
        assert_ne!(a, Secret::parse("abcdefghijABCDEFGHIJ02").unwrap());
    }

    #[test]
    fn internal_ids_are_version_7_and_sort_by_time() {
        let mut rng = rand::rng();
        let earlier = InternalId::new_v7(1_700_000_000_000, &mut rng);
        let later = InternalId::new_v7(1_700_000_000_001, &mut rng);
        assert_eq!(earlier.as_uuid().get_version_num(), 7);
        assert!(earlier < later);
    }

    #[test]
    fn parsing_rejects_wrong_input() {
        assert_eq!(
            ShortId::parse("abc"),
            Err(IdError::Length {
                expected: 10,
                found: 3
            })
        );
        assert_eq!(ShortId::parse("abcdefghi-"), Err(IdError::Alphabet));
        assert!(ShortId::parse("abcdefghiä").is_err());
        assert!(Secret::parse("abcdefghijABCDEFGHIJ0~").is_err());
    }

    proptest! {
        #[test]
        fn generated_ids_parse_back(seed in any::<[u8; 32]>()) {
            use rand::SeedableRng;
            let mut rng = rand::rngs::StdRng::from_seed(seed);
            let short = ShortId::generate(&mut rng);
            prop_assert_eq!(ShortId::parse(short.as_str()).unwrap(), short);
            let secret = Secret::generate(&mut rng);
            prop_assert_eq!(Secret::parse(secret.expose()).unwrap(), secret);
        }

        #[test]
        fn parsing_accepts_exactly_base62_of_the_right_length(input in "\\PC{0,30}") {
            let valid = input.len() == 22 && input.bytes().all(|b| b.is_ascii_alphanumeric());
            prop_assert_eq!(Secret::parse(&input).is_ok(), valid);
            let valid = input.len() == 10 && input.bytes().all(|b| b.is_ascii_alphanumeric());
            prop_assert_eq!(ShortId::parse(&input).is_ok(), valid);
        }
    }
}
