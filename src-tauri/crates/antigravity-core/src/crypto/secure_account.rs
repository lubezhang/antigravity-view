//! AES-256-GCM account storage envelope and 3-generation file reader.
//!
//! Byte-for-byte compatible with `cockpit-tools` and `Sources/AntigravityCore/Crypto/SecureAccountCrypto.swift`.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::Utc;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::ser::{Formatter, PrettyFormatter};
use serde_json::Value;

use crate::crypto::atomic_io::{ensure_not_symlink, with_file_lock, write_atomic};
use crate::crypto::CryptoError;

/// Envelope compatible byte-for-byte with `cockpit-tools` `SecureAccountEnvelope`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecureAccountEnvelope {
    pub version: i32,
    pub kind: String,
    pub algorithm: String,
    pub key_id: String,
    pub nonce: String,
    pub ciphertext: String,
    pub encrypted_at: i64,
}

impl SecureAccountEnvelope {
    pub const CURRENT_VERSION: i32 = 1;
    pub const ALGORITHM_NAME: &'static str = "AES-256-GCM";
    pub const DEFAULT_KEY_ID: &'static str = "local-secure-account-storage-v1";
    pub const ROTATION_INTERVAL_SECONDS: i64 = 30 * 24 * 60 * 60; // 2_592_000 (30 days)

    /// Returns `true` if `now - encrypted_at >= 30 days`.
    pub fn needs_rotation(&self, now: i64) -> bool {
        now - self.encrypted_at >= Self::ROTATION_INTERVAL_SECONDS
    }

    /// Returns `true` if the envelope is due for rotation as of current UTC time.
    pub fn needs_rotation_now(&self) -> bool {
        self.needs_rotation(Utc::now().timestamp())
    }
}

/// Serialize `value` as compact JSON with alphabetically sorted object keys and unescaped `/`.
pub fn to_compact_sorted_json<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, CryptoError> {
    let v = serde_json::to_value(value)?;
    Ok(serde_json::to_vec(&v)?)
}

/// Serialize `value` as pretty-printed (2-space indented) JSON with sorted object keys and unescaped `/`.
pub fn to_pretty_sorted_json<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, CryptoError> {
    let v = serde_json::to_value(value)?;
    Ok(serde_json::to_vec_pretty(&v)?)
}

/// Custom formatter matching Apple Foundation `JSONEncoder` `.prettyPrinted` (`"key" : value`).
struct SwiftPrettyFormatter<'a> {
    inner: PrettyFormatter<'a>,
}

impl<'a> SwiftPrettyFormatter<'a> {
    fn new() -> Self {
        Self {
            inner: PrettyFormatter::with_indent(b"  "),
        }
    }
}

impl<'a> Formatter for SwiftPrettyFormatter<'a> {
    fn begin_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.begin_array(writer)
    }

    fn end_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.inner.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.begin_object(writer)
    }

    fn end_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.inner.begin_object_key(writer, first)
    }

    fn end_object_key<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.end_object_key(writer)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b" : ")
    }

    fn end_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.inner.end_object_value(writer)
    }
}

/// Serialize `value` using sorted keys and Swift `JSONEncoder.prettySorted` `"key" : value` formatting.
pub fn to_swift_pretty_sorted_json<T: Serialize + ?Sized>(
    value: &T,
) -> Result<Vec<u8>, CryptoError> {
    let v = serde_json::to_value(value)?;
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, SwiftPrettyFormatter::new());
    v.serialize(&mut ser)?;
    Ok(buf)
}

/// AES-256-GCM symmetric encryption engine backed by a 32-byte local master key.
#[derive(Clone, PartialEq, Eq)]
pub struct SecureAccountCrypto {
    master_key: [u8; 32],
}

impl fmt::Debug for SecureAccountCrypto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecureAccountCrypto")
            .field("master_key", &"[REDACTED 32 bytes]")
            .finish()
    }
}

impl SecureAccountCrypto {
    /// Construct from raw 32-byte master key material.
    pub fn new(master_key_data: &[u8]) -> Result<Self, CryptoError> {
        let master_key: [u8; 32] = master_key_data.try_into().map_err(|_| {
            CryptoError::InvalidMasterKey(format!(
                "Expected 32 bytes, got {}",
                master_key_data.len()
            ))
        })?;
        Ok(Self { master_key })
    }

    /// Access the raw 32-byte master key.
    pub fn master_key_bytes(&self) -> &[u8; 32] {
        &self.master_key
    }

    /// Load an existing master key or atomically create a fresh 32-byte CSPRNG key
    /// protected by `flock`, symlink rejection, and `0o600` permissions.
    ///
    /// Format on disk: standard Base64(32 bytes) followed by `\n`.
    pub fn load_or_create(key_path: &Path, lock_path: &Path) -> Result<Self, CryptoError> {
        if let Some(dir) = key_path.parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
        }
        with_file_lock(lock_path, || {
            ensure_not_symlink(key_path)?;
            if key_path.exists() {
                return Self::load_read_only(key_path);
            }
            let mut key_bytes = [0u8; 32];
            OsRng.fill_bytes(&mut key_bytes);
            let encoded = format!("{}\n", BASE64.encode(key_bytes));
            write_atomic(encoded.as_bytes(), key_path, 0o600, false)?;
            Self::new(&key_bytes)
        })
    }

    /// Strict read-only loader (never implicitly creates a new key).
    ///
    /// Used for recovery, legacy token key loading, and `~/.cockpit_tools` import.
    pub fn load_read_only(key_path: &Path) -> Result<Self, CryptoError> {
        ensure_not_symlink(key_path)?;
        if !key_path.exists() {
            return Err(CryptoError::MissingMasterKey(key_path.display().to_string()));
        }
        let raw = fs::read_to_string(key_path)?;
        let trimmed = raw.trim();
        let decoded = BASE64.decode(trimmed).map_err(|_| {
            CryptoError::InvalidMasterKey(format!(
                "Key file at {} is not valid 32-byte Base64",
                key_path.display()
            ))
        })?;
        if decoded.len() != 32 {
            return Err(CryptoError::InvalidMasterKey(format!(
                "Key file at {} is not valid 32-byte Base64",
                key_path.display()
            )));
        }
        Self::new(&decoded)
    }

    /// Encrypt raw `plaintext` with AES-256-GCM (random 12-byte nonce, empty AAD, `ct || 16B tag`).
    pub fn seal(
        &self,
        plaintext: &[u8],
        kind: &str,
        key_id: Option<&str>,
        now: Option<i64>,
    ) -> Result<SecureAccountEnvelope, CryptoError> {
        let cipher = Aes256Gcm::new_from_slice(&self.master_key)
            .map_err(|e| CryptoError::InvalidMasterKey(e.to_string()))?;

        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let combined = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| CryptoError::EncryptionFailed(e.to_string()))?;

        Ok(SecureAccountEnvelope {
            version: SecureAccountEnvelope::CURRENT_VERSION,
            kind: kind.to_string(),
            algorithm: SecureAccountEnvelope::ALGORITHM_NAME.to_string(),
            key_id: key_id
                .unwrap_or(SecureAccountEnvelope::DEFAULT_KEY_ID)
                .to_string(),
            nonce: BASE64.encode(nonce_bytes),
            ciphertext: BASE64.encode(combined),
            encrypted_at: now.unwrap_or_else(|| Utc::now().timestamp()),
        })
    }

    /// Decrypt a `SecureAccountEnvelope`, verifying version, algorithm, optional `expected_kind`,
    /// 12-byte nonce, and 16-byte GCM authentication tag (empty AAD).
    pub fn open(
        &self,
        envelope: &SecureAccountEnvelope,
        expected_kind: Option<&str>,
    ) -> Result<Vec<u8>, CryptoError> {
        if envelope.version != SecureAccountEnvelope::CURRENT_VERSION {
            return Err(CryptoError::InvalidEnvelope(format!(
                "Unsupported version {}",
                envelope.version
            )));
        }
        if envelope.algorithm != SecureAccountEnvelope::ALGORITHM_NAME {
            return Err(CryptoError::InvalidEnvelope(format!(
                "Unsupported algorithm {}",
                envelope.algorithm
            )));
        }
        if let Some(expected) = expected_kind {
            if envelope.kind != expected {
                return Err(CryptoError::InvalidEnvelope(format!(
                    "Kind mismatch: expected {}, got {}",
                    expected, envelope.kind
                )));
            }
        }

        let nonce_bytes = BASE64
            .decode(envelope.nonce.trim())
            .map_err(|_| CryptoError::InvalidEnvelope("Invalid 12-byte nonce".to_string()))?;
        if nonce_bytes.len() != 12 {
            return Err(CryptoError::InvalidEnvelope(
                "Invalid 12-byte nonce".to_string(),
            ));
        }

        let combined = BASE64
            .decode(envelope.ciphertext.trim())
            .map_err(|_| CryptoError::InvalidEnvelope("Invalid ciphertext payload".to_string()))?;
        if combined.len() < 16 {
            return Err(CryptoError::InvalidEnvelope(
                "Invalid ciphertext payload".to_string(),
            ));
        }

        let cipher = Aes256Gcm::new_from_slice(&self.master_key)
            .map_err(|e| CryptoError::InvalidMasterKey(e.to_string()))?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        cipher
            .decrypt(nonce, combined.as_ref())
            .map_err(|e| CryptoError::DecryptionFailed(e.to_string()))
    }

    /// Encode `value` as compact sorted JSON, seal into an envelope, and serialize as pretty sorted JSON.
    pub fn seal_json<T: Serialize + ?Sized>(
        &self,
        value: &T,
        kind: &str,
        now: Option<i64>,
    ) -> Result<Vec<u8>, CryptoError> {
        let plaintext = to_compact_sorted_json(value)?;
        let envelope = self.seal(&plaintext, kind, None, now)?;
        to_pretty_sorted_json(&envelope)
    }

    /// Reads 3 generations of account file formats:
    /// 1. Whole-file `SecureAccountEnvelope` (AES-256-GCM) with 30-day rotation detection
    /// 2. Legacy plaintext JSON with nested `token_encrypted` envelope (opened via `legacy_token_crypto` or `self`)
    /// 3. Pure plaintext JSON object
    ///
    /// Returns `(plaintext_json_bytes, needs_rewrite)`.
    pub fn open_payload(
        &self,
        raw_data: &[u8],
        expected_kind: &str,
        legacy_token_crypto: Option<&SecureAccountCrypto>,
        now: Option<i64>,
    ) -> Result<(Vec<u8>, bool), CryptoError> {
        let now_ts = now.unwrap_or_else(|| Utc::now().timestamp());

        // Generation 1: whole-file SecureAccountEnvelope
        if let Ok(envelope) = serde_json::from_slice::<SecureAccountEnvelope>(raw_data) {
            if envelope.algorithm == SecureAccountEnvelope::ALGORITHM_NAME
                && envelope.version == SecureAccountEnvelope::CURRENT_VERSION
            {
                let pt = self.open(&envelope, Some(expected_kind))?;
                return Ok((pt, envelope.needs_rotation(now_ts)));
            }
        }

        // Generation 2 & 3: JSON object (with optional legacy `token_encrypted` field)
        if let Ok(Value::Object(mut dict)) = serde_json::from_slice::<Value>(raw_data) {
            if let Some(token_enc_val) = dict.get("token_encrypted").cloned() {
                if token_enc_val.is_object() {
                    let legacy = legacy_token_crypto.unwrap_or(self);
                    if let Ok(env) = serde_json::from_value::<SecureAccountEnvelope>(token_enc_val)
                    {
                        if let Ok(token_plain) = legacy.open(&env, None) {
                            if let Ok(token_json) = serde_json::from_slice::<Value>(&token_plain) {
                                dict.insert("token".to_string(), token_json);
                                dict.remove("token_encrypted");
                                let normalized = serde_json::to_vec(&Value::Object(dict))?;
                                return Ok((normalized, true));
                            }
                        }
                    }
                }
            }
            return Ok((raw_data.to_vec(), true));
        }

        Err(CryptoError::InvalidEnvelope(
            "Unrecognized file format".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("agv-sec-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_or_create_and_seal_open_with_rotation() {
        let dir = temp_dir("envelope");
        let key_path = dir.join("account_master.key");
        let lock_path = dir.join("account_master.key.lock");

        // Strict read-only must not create key
        assert!(matches!(
            SecureAccountCrypto::load_read_only(&key_path),
            Err(CryptoError::MissingMasterKey(_))
        ));

        let crypto = SecureAccountCrypto::load_or_create(&key_path, &lock_path).unwrap();
        let loaded = SecureAccountCrypto::load_read_only(&key_path).unwrap();
        assert_eq!(crypto.master_key_bytes(), loaded.master_key_bytes());

        // Disk format is base64 + newline
        let raw_key_file = fs::read_to_string(&key_path).unwrap();
        assert!(raw_key_file.ends_with('\n'));
        assert_eq!(BASE64.decode(raw_key_file.trim()).unwrap().len(), 32);

        let payload = br#"{"hello":"antigravity"}"#;
        let now = Utc::now().timestamp();
        let old_ts = now - (31 * 86_400);
        let env = crypto.seal(payload, "antigravity", None, Some(old_ts)).unwrap();
        assert_eq!(env.algorithm, "AES-256-GCM");
        assert_eq!(env.version, 1);
        assert_eq!(env.key_id, "local-secure-account-storage-v1");
        assert!(env.needs_rotation(now));

        let opened = loaded.open(&env, Some("antigravity")).unwrap();
        assert_eq!(opened, payload);

        // Wrong kind rejected
        assert!(matches!(
            loaded.open(&env, Some("other")),
            Err(CryptoError::InvalidEnvelope(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_payload_supports_all_three_generations() {
        let main_key = SecureAccountCrypto::new(&[0x11u8; 32]).unwrap();
        let legacy_key = SecureAccountCrypto::new(&[0x22u8; 32]).unwrap();
        let now = 1_800_000_000i64;

        // Gen 1: whole-file envelope (fresh -> needs_rewrite = false)
        let sealed = main_key
            .seal_json(&json!({"email": "a@example.com"}), "antigravity", Some(now))
            .unwrap();
        let (pt1, rw1) = main_key
            .open_payload(&sealed, "antigravity", Some(&legacy_key), Some(now + 100))
            .unwrap();
        assert!(!rw1);
        assert_eq!(serde_json::from_slice::<Value>(&pt1).unwrap()["email"], "a@example.com");

        // Gen 1 expired (>= 30 days -> needs_rewrite = true)
        let (_, rw1_rot) = main_key
            .open_payload(
                &sealed,
                "antigravity",
                Some(&legacy_key),
                Some(now + SecureAccountEnvelope::ROTATION_INTERVAL_SECONDS),
            )
            .unwrap();
        assert!(rw1_rot);

        // Gen 2: legacy plaintext with `token_encrypted`
        let token_env = legacy_key
            .seal(br#"{"access_token":"ya29.ok"}"#, "token", None, Some(now))
            .unwrap();
        let legacy_doc = serde_json::to_vec(&json!({
            "email": "b@example.com",
            "token_encrypted": token_env,
        }))
        .unwrap();
        let (pt2, rw2) = main_key
            .open_payload(&legacy_doc, "antigravity", Some(&legacy_key), Some(now))
            .unwrap();
        assert!(rw2);
        let parsed2: Value = serde_json::from_slice(&pt2).unwrap();
        assert!(parsed2.get("token_encrypted").is_none());
        assert_eq!(parsed2["token"]["access_token"], "ya29.ok");

        // Gen 3: pure plaintext JSON
        let plain_doc = br#"{"email":"c@example.com"}"#;
        let (pt3, rw3) = main_key
            .open_payload(plain_doc, "antigravity", Some(&legacy_key), Some(now))
            .unwrap();
        assert!(rw3);
        assert_eq!(pt3, plain_doc);
    }

    #[test]
    fn swift_pretty_sorted_json_formatting() {
        let bytes = to_swift_pretty_sorted_json(&json!({"z": "https://a/b", "a": 1})).unwrap();
        let s = String::from_utf8(bytes).unwrap();
        assert_eq!(s, "{\n  \"a\" : 1,\n  \"z\" : \"https://a/b\"\n}");
    }
}
