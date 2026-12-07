//! Second factors besides passkeys (#19): time-based one-time passwords
//! (TOTP, RFC 6238, as authenticator apps make them) and recovery codes.
//! Pure logic: the caller passes the time and the randomness.

use hmac::{Hmac, KeyInit, Mac};
use rand_core::Rng;
use sha1::Sha1;

/// Seconds per TOTP step, as every authenticator app uses by default.
pub const STEP_SECONDS: u64 = 30;
/// Digits of a TOTP code.
pub const DIGITS: u32 = 6;
/// Bytes of a new TOTP secret: 160 bits, the size RFC 4226 recommends.
pub const SECRET_BYTES: usize = 20;
/// How many recovery codes a user gets at once.
pub const RECOVERY_CODES: usize = 10;

/// The code for one time step (RFC 4226's HOTP with SHA-1, 6 digits).
pub fn code(secret: &[u8], step: u64) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC takes keys of any length");
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let binary = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    binary % 10u32.pow(DIGITS)
}

/// The time step a typed code belongs to, if it matches the step of `now`
/// or one step before or after (clocks drift), and comes after
/// `last_used`: each code works once. Spaces in the typed code are
/// ignored.
pub fn matching_step(
    secret: &[u8],
    typed: &str,
    now_unix: u64,
    last_used: Option<u64>,
) -> Option<u64> {
    let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() != DIGITS as usize || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let typed: u32 = digits.parse().ok()?;
    let current = now_unix / STEP_SECONDS;
    [current.saturating_sub(1), current, current + 1]
        .into_iter()
        .filter(|step| last_used.is_none_or(|last| *step > last))
        // Compare every candidate, so timing says nothing about which one matched.
        .fold(None, |found, step| {
            let matches = constant_time_eq(code(secret, step), typed);
            if matches && found.is_none() {
                Some(step)
            } else {
                found
            }
        })
}

fn constant_time_eq(a: u32, b: u32) -> bool {
    (a ^ b) == 0
}

/// A new random TOTP secret.
pub fn new_secret(rng: &mut impl Rng) -> [u8; SECRET_BYTES] {
    let mut secret = [0u8; SECRET_BYTES];
    rng.fill_bytes(&mut secret);
    secret
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// RFC 4648 base32 without padding, as authenticator apps expect secrets.
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// The `otpauth://` link an authenticator app reads from the QR code.
/// `issuer` is the site's name and `account` the username.
pub fn otpauth_uri(secret: &[u8], issuer: &str, account: &str) -> String {
    let issuer = percent_encode(issuer);
    format!(
        "otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
        percent_encode(account),
        base32(secret),
    )
}

/// Percent-encodes everything but unreserved characters (RFC 3986).
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Letters and digits of recovery codes: lower case, without the ones that
/// look alike (0 and o, 1 and l).
const RECOVERY_ALPHABET: &[u8; 32] = b"23456789abcdefghijkmnpqrstuvwxyz";

/// New recovery codes: 16 characters from 32 each (80 bits), shown in groups
/// of four, such as `k7mq-3xht-9cpa-wn4e`.
pub fn new_recovery_codes(rng: &mut impl Rng) -> Vec<String> {
    (0..RECOVERY_CODES)
        .map(|_| {
            let mut bytes = [0u8; 16];
            rng.fill_bytes(&mut bytes);
            let chars: Vec<char> = bytes
                .iter()
                // 32 symbols, so the low five bits are uniform.
                .map(|b| char::from(RECOVERY_ALPHABET[usize::from(b & 31)]))
                .collect();
            chars
                .chunks(4)
                .map(|c| c.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect()
}

/// A typed recovery code as it is stored (hashed): without dashes and
/// spaces, lower case. `None` when it can't be a recovery code.
pub fn normalize_recovery_code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect();
    (code.len() == 16 && code.bytes().all(|b| RECOVERY_ALPHABET.contains(&b))).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238's test secret for SHA-1.
    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn codes_follow_rfc_6238() {
        // Appendix B, the last six of the eight digits given there.
        for (time, expected) in [
            (59u64, 287_082u32),
            (1_111_111_109, 81_804),
            (1_111_111_111, 50_471),
            (1_234_567_890, 5_924),
            (2_000_000_000, 279_037),
            (20_000_000_000, 353_130),
        ] {
            assert_eq!(code(RFC_SECRET, time / STEP_SECONDS), expected, "{time}");
        }
    }

    #[test]
    fn a_code_works_within_a_step_of_now_and_only_once() {
        let now = 1_111_111_111;
        let step = now / STEP_SECONDS;
        let typed = format!("{:06}", code(RFC_SECRET, step));
        assert_eq!(matching_step(RFC_SECRET, &typed, now, None), Some(step));
        let spaced = format!("{} {}", &typed[..3], &typed[3..]);
        assert_eq!(matching_step(RFC_SECRET, &spaced, now, None), Some(step));
        // The step before and after count; two steps away don't.
        assert_eq!(
            matching_step(RFC_SECRET, &typed, now + 30, None),
            Some(step)
        );
        assert_eq!(
            matching_step(RFC_SECRET, &typed, now - 30, None),
            Some(step)
        );
        assert_eq!(matching_step(RFC_SECRET, &typed, now + 61, None), None);
        // Used once, it is refused again, and so are older codes.
        assert_eq!(matching_step(RFC_SECRET, &typed, now, Some(step)), None);
        let previous = format!("{:06}", code(RFC_SECRET, step - 1));
        assert_eq!(matching_step(RFC_SECRET, &previous, now, Some(step)), None);
        for junk in ["", "12345", "1234567", "abcdef", "12 34 5"] {
            assert_eq!(matching_step(RFC_SECRET, junk, now, None), None, "{junk:?}");
        }
    }

    #[test]
    fn secrets_are_shown_in_base32() {
        // RFC 4648's test vectors.
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32(RFC_SECRET), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
    }

    #[test]
    fn the_otpauth_link_names_site_and_account() {
        let uri = otpauth_uri(b"foobar", "Anna's Photos", "anna");
        assert_eq!(
            uri,
            "otpauth://totp/Anna%27s%20Photos:anna?secret=MZXW6YTBOI&issuer=Anna%27s%20Photos&algorithm=SHA1&digits=6&period=30"
        );
    }

    #[test]
    fn recovery_codes_are_random_and_typed_loosely() {
        let mut rng = rand::rng();
        let codes = new_recovery_codes(&mut rng);
        assert_eq!(codes.len(), RECOVERY_CODES);
        let unique: std::collections::HashSet<_> = codes.iter().collect();
        assert_eq!(unique.len(), RECOVERY_CODES);
        for code in &codes {
            assert_eq!(code.len(), 19, "{code}");
            let stored = normalize_recovery_code(code).unwrap();
            assert_eq!(
                normalize_recovery_code(&code.to_uppercase()),
                Some(stored.clone())
            );
            assert_eq!(
                normalize_recovery_code(&code.replace('-', " ")),
                Some(stored)
            );
        }
        assert_eq!(normalize_recovery_code("too-short"), None);
        assert_eq!(normalize_recovery_code("0000-0000-0000-0000"), None);
    }
}
