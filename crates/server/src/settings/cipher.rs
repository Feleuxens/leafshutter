//! Encryption for secret settings, with the key from `LEAFSHUTTER_SECRET_KEY`.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use rand::Rng;
use sha2::{Digest, Sha256};

/// How to create a key, shown when it is missing or invalid.
pub const KEY_HELP: &str = "Set LEAFSHUTTER_SECRET_KEY to 32 random bytes in base64. \
Generate one with: openssl rand -base64 32";

/// The key that encrypts secret settings.
#[derive(Clone)]
pub struct Cipher {
    cipher: XChaCha20Poly1305,
    key_id: String,
    /// The base for keys derived for other purposes (signing cookies).
    derive_base: [u8; 32],
}

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cipher(key_id: {})", self.key_id)
    }
}

/// An encrypted value as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
    pub key_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CipherError {
    #[error("LEAFSHUTTER_SECRET_KEY is not valid base64. {KEY_HELP}")]
    NotBase64,
    #[error("LEAFSHUTTER_SECRET_KEY must be 32 bytes, found {0}. {KEY_HELP}")]
    WrongLength(usize),
    #[error(
        "this value was encrypted with another LEAFSHUTTER_SECRET_KEY (key ID {0}); enter it again in the admin area"
    )]
    OtherKey(String),
    #[error("the stored value is damaged or was encrypted for another setting")]
    Damaged,
}

impl Cipher {
    /// Reads a base64-encoded 32-byte key.
    pub fn from_base64(key: &str) -> Result<Self, CipherError> {
        let bytes = STANDARD
            .decode(key.trim())
            .map_err(|_| CipherError::NotBase64)?;
        if bytes.len() != 32 {
            return Err(CipherError::WrongLength(bytes.len()));
        }
        // A short, public fingerprint of the key, stored with each value so
        // the key can be rotated later without a migration.
        let digest = Sha256::new()
            .chain_update(b"leafshutter key id\0")
            .chain_update(&bytes)
            .finalize();
        let key_id = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        let cipher = XChaCha20Poly1305::new_from_slice(&bytes)
            .map_err(|_| CipherError::WrongLength(bytes.len()))?;
        let derive_base = Sha256::new()
            .chain_update(b"leafshutter derived keys\0")
            .chain_update(&bytes)
            .finalize()
            .into();
        Ok(Self {
            cipher,
            key_id,
            derive_base,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// A key for one purpose, such as signing a cookie, derived from the
    /// secret key; never the encryption key itself.
    pub fn derived_key(&self, purpose: &str) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.derive_base)
            .chain_update(purpose.as_bytes())
            .finalize()
            .into()
    }

    /// Encrypts `plaintext`. `context` (the setting's name) is bound to the
    /// result, so a value can't be moved to another setting.
    pub fn seal(&self, context: &str, plaintext: &[u8]) -> Sealed {
        let mut nonce = [0u8; 24];
        rand::rng().fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad: context.as_bytes(),
                },
            )
            .expect("encrypting a short value cannot fail");
        Sealed {
            nonce: nonce.to_vec(),
            ciphertext,
            key_id: self.key_id.clone(),
        }
    }

    pub fn open(&self, context: &str, sealed: &Sealed) -> Result<Vec<u8>, CipherError> {
        if sealed.key_id != self.key_id {
            return Err(CipherError::OtherKey(sealed.key_id.clone()));
        }
        let nonce = XNonce::try_from(sealed.nonce.as_slice()).map_err(|_| CipherError::Damaged)?;
        self.cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &sealed.ciphertext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| CipherError::Damaged)
    }
}

#[cfg(test)]
pub fn test_cipher() -> Cipher {
    Cipher::from_base64(&STANDARD.encode([7u8; 32])).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_values_open_with_the_same_key_and_context() {
        let cipher = test_cipher();
        let sealed = cipher.seal("smtp.password", b"hunter2");
        assert_ne!(sealed.ciphertext, b"hunter2");
        assert_eq!(cipher.open("smtp.password", &sealed).unwrap(), b"hunter2");
    }

    #[test]
    fn a_value_cannot_be_moved_to_another_setting() {
        let cipher = test_cipher();
        let sealed = cipher.seal("smtp.password", b"hunter2");
        assert!(matches!(
            cipher.open("storage.key", &sealed),
            Err(CipherError::Damaged)
        ));
    }

    #[test]
    fn another_key_is_recognised() {
        let other = Cipher::from_base64(&STANDARD.encode([8u8; 32])).unwrap();
        let sealed = other.seal("x", b"value");
        assert!(matches!(
            test_cipher().open("x", &sealed),
            Err(CipherError::OtherKey(_))
        ));
        assert_ne!(other.key_id(), test_cipher().key_id());
    }

    #[test]
    fn tampering_is_detected() {
        let cipher = test_cipher();
        let mut sealed = cipher.seal("x", b"value");
        sealed.ciphertext[0] ^= 1;
        assert!(matches!(
            cipher.open("x", &sealed),
            Err(CipherError::Damaged)
        ));
    }

    #[test]
    fn invalid_keys_explain_how_to_make_one() {
        let short = Cipher::from_base64(&STANDARD.encode([1u8; 16])).unwrap_err();
        assert!(short.to_string().contains("openssl rand -base64 32"));
        assert!(matches!(
            Cipher::from_base64("not base64!"),
            Err(CipherError::NotBase64)
        ));
    }

    #[test]
    fn the_key_never_appears_in_debug_output() {
        let key = STANDARD.encode([7u8; 32]);
        assert!(!format!("{:?}", Cipher::from_base64(&key).unwrap()).contains(&key));
    }
}
