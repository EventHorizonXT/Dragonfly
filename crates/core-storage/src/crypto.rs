//! Authenticated encryption (ChaCha20-Poly1305) for sensitive `kv_settings`
//! values such as WebDAV passwords and cloud drive tokens.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use core_model::AppError;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

const PREFIX: &str = "enc:v1:";
const NONCE_LEN: usize = 12;

/// Symmetric AEAD cipher derived from an application/device master secret.
#[derive(Clone)]
pub struct SecretCipher {
    key_bytes: [u8; 32],
}

impl SecretCipher {
    /// Derives a 256-bit key from arbitrary secret material via SHA-256.
    pub fn from_secret(secret: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"omnibox-kv-secret-v1:");
        hasher.update(secret);
        let digest = hasher.finalize();
        let mut key_bytes = [0u8; 32];
        key_bytes.copy_from_slice(&digest);
        Self { key_bytes }
    }

    /// Encrypts plaintext into `"enc:v1:<base64(nonce || ciphertext)>"`.
    pub fn encrypt(&self, plaintext: &str) -> Result<String, AppError> {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key_bytes));
        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| AppError::Storage("Failed to encrypt sensitive setting".into()))?;

        let mut combined = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        Ok(format!("{PREFIX}{}", STANDARD.encode(combined)))
    }

    /// Decrypts a value previously produced by [`Self::encrypt`].
    pub fn decrypt(&self, encoded: &str) -> Result<String, AppError> {
        let b64 = encoded.strip_prefix(PREFIX).ok_or_else(|| {
            AppError::Storage("Stored secret is missing expected encryption prefix".into())
        })?;
        let combined = STANDARD
            .decode(b64)
            .map_err(|_| AppError::Storage("Stored secret contains invalid Base64".into()))?;
        if combined.len() <= NONCE_LEN {
            return Err(AppError::Storage(
                "Stored secret ciphertext is truncated".into(),
            ));
        }

        let (nonce_bytes, ciphertext) = combined.split_at(NONCE_LEN);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key_bytes));
        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| AppError::Storage("Failed to decrypt sensitive setting".into()))?;

        String::from_utf8(plaintext)
            .map_err(|_| AppError::Storage("Decrypted secret is not valid UTF-8".into()))
    }
}
