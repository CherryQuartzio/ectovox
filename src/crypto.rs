use std::fs;
use std::path::Path;

use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use rand::RngExt;

use crate::error::AppError;

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const CIPHERTEXT_PREFIX: &str = "enc:v1:";

/// AES-256-GCM secret box for encrypting API keys and tokens stored in SQLite.
#[derive(Clone)]
pub struct SecretBox {
    cipher: Aes256Gcm,
}

impl SecretBox {
    /// Create a `SecretBox` from raw 32-byte key material.
    pub fn from_bytes(key: &[u8; KEY_LEN]) -> Self {
        let cipher = Aes256Gcm::new_from_slice(key).expect("32-byte key is valid for AES-256-GCM");
        Self { cipher }
    }

    /// Load the master key from `ECTOVOX_MASTER_KEY` (base64-encoded 32 bytes),
    /// or load/generate a persistent `0600` key file at `<data_dir>/.master_key`.
    pub fn load_or_create(data_dir: &Path) -> Result<Self, AppError> {
        if let Ok(env_val) = std::env::var("ECTOVOX_MASTER_KEY") {
            let trimmed = env_val.trim();
            if !trimmed.is_empty() {
                let decoded = B64.decode(trimmed).map_err(|_| {
                    AppError::Internal("ECTOVOX_MASTER_KEY must be valid base64".into())
                })?;
                let key: [u8; KEY_LEN] = decoded.try_into().map_err(|_| {
                    AppError::Internal("ECTOVOX_MASTER_KEY must decode to exactly 32 bytes".into())
                })?;
                return Ok(Self::from_bytes(&key));
            }
        }

        fs::create_dir_all(data_dir)
            .map_err(|e| AppError::Internal(format!("failed to create data dir: {e}")))?;
        let key_path = data_dir.join(".master_key");

        if key_path.exists() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let meta = fs::metadata(&key_path)
                    .map_err(|e| AppError::Internal(format!("failed to stat .master_key: {e}")))?;
                let mode = meta.permissions().mode() & 0o777;
                if mode & 0o077 != 0 {
                    tracing::warn!(
                        path = %key_path.display(),
                        mode = format!("{mode:o}"),
                        ".master_key had overly permissive mode; tightening to 0600"
                    );
                    fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600)).map_err(
                        |e| AppError::Internal(format!("failed to chmod .master_key: {e}")),
                    )?;
                }
            }
            let raw = fs::read_to_string(&key_path)
                .map_err(|e| AppError::Internal(format!("failed to read .master_key: {e}")))?;
            let decoded = B64
                .decode(raw.trim())
                .map_err(|_| AppError::Internal(".master_key contains invalid base64".into()))?;
            let key: [u8; KEY_LEN] = decoded.try_into().map_err(|_| {
                AppError::Internal(".master_key must decode to exactly 32 bytes".into())
            })?;
            return Ok(Self::from_bytes(&key));
        }

        let key: [u8; KEY_LEN] = rand::rng().random();
        let encoded = B64.encode(key);
        write_key_file_secure(&key_path, encoded.as_bytes())?;

        tracing::warn!(
            path = %key_path.display(),
            "ECTOVOX_MASTER_KEY not set; generated local master key file. Back it up or set ECTOVOX_MASTER_KEY in env."
        );
        Ok(Self::from_bytes(&key))
    }

    /// Encrypt plaintext into `enc:v1:<base64(nonce || ciphertext)>`.
    /// Empty strings stay empty so optional keys remain unset cleanly.
    pub fn encrypt(&self, plaintext: &str) -> Result<String, AppError> {
        if plaintext.is_empty() {
            return Ok(String::new());
        }
        let nonce_bytes: [u8; NONCE_LEN] = rand::rng().random();
        let nonce = Nonce::from(nonce_bytes);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plaintext.as_bytes())
            .map_err(|_| AppError::Internal("encryption failed".into()))?;

        let mut combined = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);
        Ok(format!("{CIPHERTEXT_PREFIX}{}", B64.encode(combined)))
    }

    /// Decrypt a value produced by `encrypt`. Empty strings return empty.
    pub fn decrypt(&self, stored: &str) -> Result<String, AppError> {
        if stored.is_empty() {
            return Ok(String::new());
        }
        let payload = stored
            .strip_prefix(CIPHERTEXT_PREFIX)
            .ok_or_else(|| AppError::Internal("stored secret missing enc:v1: prefix".into()))?;
        let combined = B64
            .decode(payload)
            .map_err(|_| AppError::Internal("stored secret has invalid base64".into()))?;
        if combined.len() <= NONCE_LEN {
            return Err(AppError::Internal("stored secret is truncated".into()));
        }
        let (nonce_bytes, ciphertext) = combined.split_at(NONCE_LEN);
        let nonce = Nonce::try_from(nonce_bytes)
            .map_err(|_| AppError::Internal("stored secret has invalid nonce".into()))?;
        let plaintext = self.cipher.decrypt(&nonce, ciphertext).map_err(|_| {
            AppError::Internal("secret decryption failed (wrong master key?)".into())
        })?;
        String::from_utf8(plaintext)
            .map_err(|_| AppError::Internal("decrypted secret is not valid UTF-8".into()))
    }
}

/// Atomically create the master key file with `0600` permissions on Unix so it is
/// never world-readable, even briefly.
fn write_key_file_secure(path: &Path, contents: &[u8]) -> Result<(), AppError> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| AppError::Internal(format!("failed to create .master_key: {e}")))?;
    file.write_all(contents)
        .map_err(|e| AppError::Internal(format!("failed to write .master_key: {e}")))?;
    file.sync_all()
        .map_err(|e| AppError::Internal(format!("failed to sync .master_key: {e}")))?;
    Ok(())
}

/// Returns true if a non-empty encrypted secret is stored.
#[allow(dead_code)]
pub fn has_secret(stored: &str) -> bool {
    !stored.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_encrypt_decrypt() {
        let sb = SecretBox::from_bytes(&[42u8; KEY_LEN]);
        let secret = "sk-test-super-secret-value";
        let enc = sb.encrypt(secret).unwrap();
        assert!(enc.starts_with(CIPHERTEXT_PREFIX));
        assert_ne!(enc, secret);
        assert_eq!(sb.decrypt(&enc).unwrap(), secret);
    }

    #[test]
    fn empty_string_stays_empty() {
        let sb = SecretBox::from_bytes(&[7u8; KEY_LEN]);
        assert_eq!(sb.encrypt("").unwrap(), "");
        assert_eq!(sb.decrypt("").unwrap(), "");
    }

    #[test]
    fn wrong_key_fails_decryption() {
        let a = SecretBox::from_bytes(&[1u8; KEY_LEN]);
        let b = SecretBox::from_bytes(&[2u8; KEY_LEN]);
        let enc = a.encrypt("token").unwrap();
        assert!(b.decrypt(&enc).is_err());
    }

    #[test]
    fn nonce_is_randomized_per_call() {
        let sb = SecretBox::from_bytes(&[9u8; KEY_LEN]);
        let e1 = sb.encrypt("same").unwrap();
        let e2 = sb.encrypt("same").unwrap();
        assert_ne!(e1, e2);
    }
}
