//! Password hashing with Argon2id.

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};

/// Shortest and longest accepted password, in characters.
pub const MIN_LEN: usize = 10;
pub const MAX_LEN: usize = 1024;

/// Hashes and checks passwords. Cheap to clone.
#[derive(Clone)]
pub struct Passwords {
    params: Params,
    /// A hash of a random password, checked when a sign-in names an unknown
    /// user, so the answer takes as long as for a known one.
    dummy_hash: String,
}

impl std::fmt::Debug for Passwords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Passwords")
            .field("params", &self.params)
            .finish()
    }
}

impl Passwords {
    /// `memory_kib`, `iterations` and `parallelism` are Argon2id's cost
    /// parameters (`m`, `t`, `p`).
    pub fn new(memory_kib: u32, iterations: u32, parallelism: u32) -> anyhow::Result<Self> {
        let params = Params::new(memory_kib, iterations, parallelism, None)
            .map_err(|e| anyhow::anyhow!("invalid Argon2 parameters: {e}"))?;
        let mut random = [0u8; 32];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut random);
        let dummy_hash = Self::hasher(&params)
            .hash_password(&random)
            .map_err(|e| anyhow::anyhow!("cannot hash: {e}"))?
            .to_string();
        Ok(Self { params, dummy_hash })
    }

    fn hasher(params: &Params) -> Argon2<'static> {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone())
    }

    /// Hashes a password. Runs on a blocking thread: hashing takes tens of
    /// milliseconds on purpose.
    pub async fn hash(&self, password: &str) -> anyhow::Result<String> {
        let (params, password) = (self.params.clone(), password.to_owned());
        tokio::task::spawn_blocking(move || {
            Self::hasher(&params)
                .hash_password(password.as_bytes())
                .map(|h| h.to_string())
                .map_err(|e| anyhow::anyhow!("cannot hash: {e}"))
        })
        .await?
    }

    /// Checks a password against a stored hash. With no stored hash (unknown
    /// user, or no password set) it still does the work and returns false.
    pub async fn verify(&self, password: &str, stored: Option<&str>) -> bool {
        let known = stored.is_some();
        let hash = stored.unwrap_or(&self.dummy_hash).to_owned();
        let (params, password) = (self.params.clone(), password.to_owned());
        let matches = tokio::task::spawn_blocking(move || {
            // The stored hash carries its own parameters; these only build the verifier.
            Self::hasher(&params)
                .verify_password(password.as_bytes(), hash.as_str())
                .is_ok()
        })
        .await
        .unwrap_or(false);
        known && matches
    }
}

/// Checks a new password. Returns a message for the user when it is not allowed.
pub fn check_new(password: &str) -> Result<(), String> {
    let len = password.chars().count();
    if len < MIN_LEN {
        Err(format!("use at least {MIN_LEN} characters"))
    } else if len > MAX_LEN {
        Err(format!("use at most {MAX_LEN} characters"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub fn for_tests() -> Passwords {
    // Minimal cost, so tests stay fast. Never use these values in production.
    Passwords::new(256, 1, 1).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_verify_and_use_argon2id() {
        let passwords = for_tests();
        let hash = passwords.hash("correct horse battery").await.unwrap();
        assert!(hash.starts_with("$argon2id$v=19$"));
        assert!(passwords.verify("correct horse battery", Some(&hash)).await);
        assert!(!passwords.verify("wrong", Some(&hash)).await);
        assert!(!passwords.verify("anything", None).await);
    }

    #[tokio::test]
    async fn hashes_keep_their_own_parameters() {
        let strong = Passwords::new(1024, 2, 1).unwrap();
        let hash = strong.hash("correct horse battery").await.unwrap();
        assert!(hash.contains("m=1024,t=2,p=1"));
        assert!(
            for_tests()
                .verify("correct horse battery", Some(&hash))
                .await
        );
    }

    #[test]
    fn new_passwords_need_a_reasonable_length() {
        assert!(check_new("short").is_err());
        assert!(check_new("ten chars!").is_ok());
        assert!(check_new(&"x".repeat(MAX_LEN + 1)).is_err());
    }
}
