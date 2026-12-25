//! Encryption for secrets at rest (database and Valkey), keyed by `APP_SECRET_KEY`.

use anyhow::{Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use sha2::{Digest, Sha256};

const PREFIX: &str = "enc:v1:";
const NONCE_LEN: usize = 24;

#[derive(Clone)]
pub struct SecretBox(XChaCha20Poly1305);

impl SecretBox {
    pub fn new(secret_key: &str) -> Self {
        let key = Sha256::new()
            .chain_update(b"immich.gg secret box v1\0")
            .chain_update(secret_key.as_bytes())
            .finalize();
        Self(XChaCha20Poly1305::new(&key))
    }

    /// `context` binds the ciphertext to where it is stored, so it cannot be moved elsewhere.
    pub fn seal(&self, context: &str, plaintext: &str) -> String {
        let nonce: [u8; NONCE_LEN] = rand::random();
        let payload = Payload {
            msg: plaintext.as_bytes(),
            aad: context.as_bytes(),
        };
        let ciphertext = self
            .0
            .encrypt(&XNonce::from(nonce), payload)
            .expect("XChaCha20-Poly1305 encryption of a small buffer cannot fail");
        let mut bytes = nonce.to_vec();
        bytes.extend(ciphertext);
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
    }

    /// Values without the prefix (e.g. typed into the table by hand) are returned unchanged.
    pub fn open(&self, context: &str, stored: &str) -> Result<String> {
        let Some(encoded) = stored.strip_prefix(PREFIX) else {
            return Ok(stored.to_owned());
        };
        let failed =
            || anyhow!("cannot decrypt `{context}`: APP_SECRET_KEY does not match the stored data");
        let bytes = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| failed())?;
        let (nonce, ciphertext) = bytes.split_at_checked(NONCE_LEN).ok_or_else(failed)?;
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| failed())?;
        let payload = Payload {
            msg: ciphertext,
            aad: context.as_bytes(),
        };
        let plaintext = self
            .0
            .decrypt(&XNonce::from(nonce), payload)
            .map_err(|_| failed())?;
        String::from_utf8(plaintext).map_err(|_| failed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_is_randomized() {
        let secrets = SecretBox::new("key");
        let a = secrets.seal("K", "hunter2");
        let b = secrets.seal("K", "hunter2");
        assert_ne!(a, b);
        assert!(!a.contains("hunter2"));
        assert_eq!(secrets.open("K", &a).unwrap(), "hunter2");
    }

    #[test]
    fn rejects_wrong_key_context_and_tampering() {
        let secrets = SecretBox::new("key");
        let sealed = secrets.seal("K", "hunter2");
        assert!(SecretBox::new("other").open("K", &sealed).is_err());
        assert!(secrets.open("OTHER", &sealed).is_err());
        assert!(secrets.open("K", &format!("{sealed}AA")).is_err());
        assert!(secrets.open("K", "enc:v1:AA").is_err());
    }

    #[test]
    fn plaintext_passes_through() {
        assert_eq!(SecretBox::new("key").open("K", "plain").unwrap(), "plain");
    }
}
