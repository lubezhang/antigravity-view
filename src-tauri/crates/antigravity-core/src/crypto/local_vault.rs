//! Subkey derivation & identity fingerprinting for `mfa_vault.sqlite`.
//!
//! Matches `cockpit-tools` and `Sources/AntigravityCore/Crypto/LocalVaultCipher.swift` verbatim.

use std::fmt;

use hmac::{Hmac, Mac};
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::Sha256;

use crate::crypto::secure_account::{SecureAccountCrypto, SecureAccountEnvelope};
use crate::crypto::CryptoError;

type HmacSha256 = Hmac<Sha256>;

const SUBKEY_PREFIX: &[u8] = b"cockpit-local-vault-encryption:";

/// Subkey derivation and authenticated encryption for `mfa_vault.sqlite` records.
#[derive(Clone, PartialEq, Eq)]
pub struct LocalVaultCipher {
    master_key: [u8; 32],
}

impl fmt::Debug for LocalVaultCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalVaultCipher")
            .field("master_key", &"[REDACTED 32 bytes]")
            .finish()
    }
}

impl LocalVaultCipher {
    /// Construct from raw 32-byte master key material.
    pub fn new(master_key_data: &[u8]) -> Result<Self, CryptoError> {
        let master_key: [u8; 32] = master_key_data.try_into().map_err(|_| {
            CryptoError::InvalidMasterKey("Expected 32-byte master key".to_string())
        })?;
        Ok(Self { master_key })
    }

    /// Construct from an existing [`SecureAccountCrypto`] instance.
    pub fn from_crypto(crypto: &SecureAccountCrypto) -> Self {
        Self {
            master_key: *crypto.master_key_bytes(),
        }
    }

    /// Derive a 32-byte subkey via `HMAC-SHA256(master_key, "cockpit-local-vault-encryption:" + kind)`.
    pub fn derived_subkey(&self, kind: &str) -> [u8; 32] {
        let mut mac =
            HmacSha256::new_from_slice(&self.master_key).expect("HMAC accepts any key size");
        mac.update(SUBKEY_PREFIX);
        mac.update(kind.as_bytes());
        let result = mac.finalize().into_bytes();
        let mut out = [0u8; 32];
        out.copy_from_slice(&result);
        out
    }

    /// Compute 32-byte identity fingerprint via `HMAC-SHA256(master_key, kind + secret_identity)`.
    pub fn identity_blob(&self, kind: &str, secret_identity: &str) -> Vec<u8> {
        let mut mac =
            HmacSha256::new_from_slice(&self.master_key).expect("HMAC accepts any key size");
        mac.update(kind.as_bytes());
        mac.update(secret_identity.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }

    /// Encrypt `value` under the subkey derived for `kind`, returning pretty sorted envelope JSON.
    pub fn seal<T: Serialize + ?Sized>(
        &self,
        value: &T,
        kind: &str,
        now: Option<i64>,
    ) -> Result<String, CryptoError> {
        let subkey = self.derived_subkey(kind);
        let sub_crypto = SecureAccountCrypto::new(&subkey)?;
        let data = sub_crypto.seal_json(value, kind, now)?;
        String::from_utf8(data).map_err(|e| CryptoError::EncryptionFailed(e.to_string()))
    }

    /// Decrypt an envelope JSON string under the subkey derived for `kind`.
    pub fn open<T: DeserializeOwned>(
        &self,
        ciphertext_json: &str,
        kind: &str,
    ) -> Result<T, CryptoError> {
        let subkey = self.derived_subkey(kind);
        let sub_crypto = SecureAccountCrypto::new(&subkey)?;
        let env: SecureAccountEnvelope = serde_json::from_str(ciphertext_json)?;
        let plain = sub_crypto.open(&env, Some(kind))?;
        Ok(serde_json::from_slice(&plain)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct SampleSecret {
        label: String,
        secret: String,
    }

    #[test]
    fn subkey_and_identity_are_deterministic_and_isolated() {
        let cipher = LocalVaultCipher::new(&[0x42u8; 32]).unwrap();
        let k1 = cipher.derived_subkey("totp");
        let k2 = cipher.derived_subkey("totp");
        let k3 = cipher.derived_subkey("backup");
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);

        let id1 = cipher.identity_blob("totp", "alice@example.com");
        let id2 = cipher.identity_blob("totp", "bob@example.com");
        assert_eq!(id1.len(), 32);
        assert_ne!(id1, id2);
    }

    #[test]
    fn seal_open_roundtrip_and_kind_isolation() {
        let cipher = LocalVaultCipher::new(&[0x7Au8; 32]).unwrap();
        let entry = SampleSecret {
            label: "alice@example.com".to_string(),
            secret: "JBSWY3DPEHPK3PXP".to_string(),
        };
        let sealed = cipher.seal(&entry, "mfa_totp", Some(1_800_000_000)).unwrap();
        let opened: SampleSecret = cipher.open(&sealed, "mfa_totp").unwrap();
        assert_eq!(opened, entry);

        // Opening with different kind fails
        let err = cipher.open::<SampleSecret>(&sealed, "other_kind");
        assert!(err.is_err());
    }
}
