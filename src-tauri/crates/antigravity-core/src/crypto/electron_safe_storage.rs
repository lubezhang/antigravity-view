//! Decrypts Electron `safeStorage` blobs (`v10` / `v11` + PBKDF2-HMAC-SHA1 + AES-128-CBC).
//!
//! Matches `Sources/AntigravityCore/Crypto/ElectronSafeStorage.swift` verbatim.

use aes::Aes128;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use pbkdf2::pbkdf2_hmac;
use serde_json::Value;
use sha1::Sha1;

type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes128CbcEnc = cbc::Encryptor<Aes128>;

const PBKDF2_SALT: &[u8] = b"saltysalt";
const AES_CBC_IV: [u8; 16] = [0x20u8; 16];

/// macOS Keychain `(service, account)` probe candidate for Electron `safeStorage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeychainCandidate {
    pub service: &'static str,
    pub account: Option<&'static str>,
}

/// Default macOS Keychain candidates for Antigravity IDE Safe Storage.
pub const KEYCHAIN_CANDIDATES: &[KeychainCandidate] = &[
    KeychainCandidate {
        service: "Antigravity IDE Safe Storage",
        account: Some("Antigravity IDE Key"),
    },
    KeychainCandidate {
        service: "Antigravity IDE Safe Storage",
        account: None,
    },
    KeychainCandidate {
        service: "Antigravity Safe Storage",
        account: Some("Antigravity Key"),
    },
    KeychainCandidate {
        service: "Antigravity Safe Storage",
        account: Some("Antigravity Safe Storage"),
    },
    KeychainCandidate {
        service: "Antigravity Safe Storage",
        account: None,
    },
];

/// Namespace struct mirroring Swift `ElectronSafeStorage` static methods.
pub struct ElectronSafeStorage;

impl ElectronSafeStorage {
    pub const KEYCHAIN_CANDIDATES: &'static [KeychainCandidate] = KEYCHAIN_CANDIDATES;

    pub fn decode_stored_blob(raw: &str) -> Option<Vec<u8>> {
        decode_stored_blob(raw)
    }

    pub fn decrypt(blob: &[u8], password: &str) -> Option<Vec<u8>> {
        decrypt(blob, password)
    }

    pub fn encrypt_for_testing(
        plaintext: &[u8],
        password: &str,
        version: &str,
        iterations: u32,
    ) -> Option<Vec<u8>> {
        encrypt_for_testing(plaintext, password, version, iterations)
    }
}

/// Extract raw encrypted bytes from:
/// 1. Node Buffer JSON `{"type":"Buffer","data":[...]}`
/// 2. JSON integer array `[118, 49, 48, ...]`
/// 3. Standard Base64 (decoded length > 3)
/// 4. Even-length hexadecimal string
pub fn decode_stored_blob(raw: &str) -> Option<Vec<u8>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('{') {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
            if let Some(Value::Array(arr)) = obj.get("data") {
                if let Some(bytes) = json_int_array_to_bytes(arr) {
                    return Some(bytes);
                }
            }
        }
    }

    if trimmed.starts_with('[') {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
            if let Some(bytes) = json_int_array_to_bytes(&arr) {
                return Some(bytes);
            }
        }
    }

    if let Ok(b64) = BASE64.decode(trimmed) {
        if b64.len() > 3 {
            return Some(b64);
        }
    }

    if trimmed.len().is_multiple_of(2) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Ok(bytes) = hex::decode(trimmed) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }

    None
}

fn json_int_array_to_bytes(arr: &[Value]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let n = item.as_i64()?;
        let clamped = n.clamp(0, 255) as u8;
        out.push(clamped);
    }
    Some(out)
}

/// Decrypt `v10` / `v11` Electron `safeStorage` ciphertext with the given Keychain password.
///
/// - `v10`: PBKDF2-HMAC-SHA1 (1003 iterations, salt `"saltysalt"`, 16-byte key) + AES-128-CBC + PKCS7 (IV = 16x `0x20`).
/// - `v11`: tries 1003 iterations first; if decryption fails or output is not valid UTF-8, falls back to 1 iteration.
pub fn decrypt(blob: &[u8], password: &str) -> Option<Vec<u8>> {
    if blob.len() <= 3 {
        return None;
    }
    let prefix = &blob[..3];
    if prefix != b"v10" && prefix != b"v11" {
        return None;
    }
    let body = &blob[3..];

    let key_1003 = derive_key(password, 1003);
    if let Some(plain) = aes128_cbc_decrypt(body, &key_1003, &AES_CBC_IV) {
        if prefix == b"v10" || std::str::from_utf8(&plain).is_ok() {
            return Some(plain);
        }
    }

    if prefix == b"v11" {
        let key_1 = derive_key(password, 1);
        if let Some(plain) = aes128_cbc_decrypt(body, &key_1, &AES_CBC_IV) {
            return Some(plain);
        }
    }

    None
}

/// Encrypt plaintext in Electron `safeStorage` format for unit testing and round-trip verification.
pub fn encrypt_for_testing(
    plaintext: &[u8],
    password: &str,
    version: &str,
    iterations: u32,
) -> Option<Vec<u8>> {
    let key = derive_key(password, iterations);
    let encrypted = aes128_cbc_encrypt(plaintext, &key, &AES_CBC_IV)?;
    let mut out = Vec::with_capacity(version.len() + encrypted.len());
    out.extend_from_slice(version.as_bytes());
    out.extend_from_slice(&encrypted);
    Some(out)
}

fn derive_key(password: &str, iterations: u32) -> [u8; 16] {
    let mut key = [0u8; 16];
    pbkdf2_hmac::<Sha1>(password.as_bytes(), PBKDF2_SALT, iterations, &mut key);
    key
}

fn aes128_cbc_decrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Option<Vec<u8>> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let mut buf = data.to_vec();
    let dec = Aes128CbcDec::new_from_slices(key, iv).ok()?;
    let plain = dec.decrypt_padded_mut::<Pkcs7>(&mut buf).ok()?;
    Some(plain.to_vec())
}

fn aes128_cbc_encrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Option<Vec<u8>> {
    let msg_len = data.len();
    let padded_len = (msg_len / 16 + 1) * 16;
    let mut buf = vec![0u8; padded_len];
    buf[..msg_len].copy_from_slice(data);
    let enc = Aes128CbcEnc::new_from_slices(key, iv).ok()?;
    let ct = enc.encrypt_padded_mut::<Pkcs7>(&mut buf, msg_len).ok()?;
    Some(ct.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v10_and_v11_roundtrip() {
        let secret = br#"{"signedIn":true,"email":"alice@example.com"}"#;
        let v10 = encrypt_for_testing(secret, "mock-keychain-secret", "v10", 1003).unwrap();
        assert_eq!(decrypt(&v10, "mock-keychain-secret").as_deref(), Some(&secret[..]));

        let v11_1 = encrypt_for_testing(secret, "mock-keychain-secret", "v11", 1).unwrap();
        assert_eq!(decrypt(&v11_1, "mock-keychain-secret").as_deref(), Some(&secret[..]));

        let v11_1003 = encrypt_for_testing(secret, "mock-keychain-secret", "v11", 1003).unwrap();
        assert_eq!(decrypt(&v11_1003, "mock-keychain-secret").as_deref(), Some(&secret[..]));

        // Wrong password returns None
        assert!(decrypt(&v10, "wrong-password").is_none());
    }

    #[test]
    fn decode_stored_blob_all_formats() {
        let sample = b"v10\x01\x02\x03\x04";

        // Node Buffer JSON
        let buf_json = r#"{"type":"Buffer","data":[118,49,48,1,2,3,4]}"#;
        assert_eq!(decode_stored_blob(buf_json).as_deref(), Some(&sample[..]));

        // Int array JSON (with clamping)
        let arr_json = "[118, 49, 48, 1, 2, 3, 4]";
        assert_eq!(decode_stored_blob(arr_json).as_deref(), Some(&sample[..]));

        // Base64
        let b64 = BASE64.encode(sample);
        assert_eq!(decode_stored_blob(&b64).as_deref(), Some(&sample[..]));

        // Hex (avoid accidental base64 match by using non-base64-length or direct check)
        // Use 6 bytes = 12 hex chars (Base64 would decode 12 chars to 9 bytes, so let's test odd-mod-4 hex e.g. 5 bytes = 10 hex chars)
        let five_bytes = b"v10\xab\xcd";
        let hex_str = hex::encode(five_bytes);
        assert_eq!(decode_stored_blob(&hex_str).as_deref(), Some(&five_bytes[..]));
    }
}
