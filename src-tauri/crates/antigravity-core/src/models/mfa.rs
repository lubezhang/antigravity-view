use std::collections::HashMap;

use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use url::Url;
use uuid::Uuid;

type HmacSha1 = Hmac<Sha1>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfaVaultEntry {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    /// Base32 normalized secret.
    pub secret: String,
    #[serde(default = "default_digits")]
    pub digits: i32,
    #[serde(default = "default_period")]
    pub period: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default = "now_unix_seconds")]
    pub created_at: i64,
    #[serde(default = "now_unix_seconds")]
    pub updated_at: i64,
}

impl MfaVaultEntry {
    pub fn new(
        label: impl Into<String>,
        issuer: Option<String>,
        account_email: Option<String>,
        secret: impl AsRef<str>,
        digits: i32,
        period: i32,
        notes: Option<String>,
    ) -> Self {
        let now = now_unix_seconds();
        Self {
            id: new_uuid_lowercase(),
            label: label.into(),
            issuer,
            account_email,
            secret: TotpGenerator::normalize_base32(secret.as_ref()),
            digits,
            period,
            notes,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn secret_identity(&self) -> String {
        let issuer_lower = self
            .issuer
            .as_deref()
            .map(str::to_lowercase)
            .unwrap_or_default();
        format!(
            "{}|{}|{}",
            self.secret,
            self.label.to_lowercase(),
            issuer_lower
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfaCheckpointMeta {
    pub id: String,
    pub created_at: i64,
    pub entry_count: i32,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpCode {
    pub code: String,
    pub remaining_seconds: i32,
}

pub struct TotpGenerator;

impl TotpGenerator {
    pub fn normalize_base32(raw: &str) -> String {
        raw.to_ascii_uppercase()
            .chars()
            .filter(|c| matches!(c, 'A'..='Z' | '2'..='7'))
            .collect()
    }

    pub fn decode_base32(input: &str) -> Option<Vec<u8>> {
        let cleaned = Self::normalize_base32(input);
        if cleaned.is_empty() {
            return None;
        }

        let mut buffer: u32 = 0;
        let mut bits_left: i32 = 0;
        let mut output = Vec::with_capacity((cleaned.len() * 5) / 8);

        for b in cleaned.bytes() {
            let val: u32 = match b {
                b'A'..=b'Z' => (b - b'A') as u32,
                b'2'..=b'7' => (b - b'2' + 26) as u32,
                _ => return None,
            };
            buffer = (buffer << 5) | val;
            bits_left += 5;
            if bits_left >= 8 {
                bits_left -= 8;
                output.push(((buffer >> bits_left) & 0xFF) as u8);
            }
        }

        if output.is_empty() {
            None
        } else {
            Some(output)
        }
    }

    /// Generate RFC 6238 HMAC-SHA1 TOTP code and remaining seconds in current period.
    pub fn generate(
        secret: &str,
        digits: i32,
        period: i32,
        now_unix_sec: i64,
    ) -> Option<TotpCode> {
        if period <= 0 || now_unix_sec < 0 {
            return None;
        }
        let key_data = Self::decode_base32(secret)?;
        let period_i64 = i64::from(period);
        let counter = (now_unix_sec / period_i64) as u64;
        let remaining = period - (now_unix_sec % period_i64) as i32;

        let mut mac = HmacSha1::new_from_slice(&key_data).ok()?;
        mac.update(&counter.to_be_bytes());
        let digest = mac.finalize().into_bytes();
        if digest.len() < 20 {
            return None;
        }

        let offset = (digest[digest.len() - 1] & 0x0F) as usize;
        if offset + 3 >= digest.len() {
            return None;
        }
        let truncated = (u32::from(digest[offset] & 0x7F) << 24)
            | (u32::from(digest[offset + 1]) << 16)
            | (u32::from(digest[offset + 2]) << 8)
            | u32::from(digest[offset + 3]);

        let clamped_digits = digits.clamp(6, 8) as u32;
        let modulo = 10u32.pow(clamped_digits);
        let otp = truncated % modulo;
        let formatted = format!("{otp:0width$}", width = clamped_digits as usize);

        Some(TotpCode {
            code: formatted,
            remaining_seconds: remaining,
        })
    }

    pub fn generate_now(secret: &str, digits: i32, period: i32) -> Option<TotpCode> {
        Self::generate(secret, digits, period, Utc::now().timestamp())
    }

    pub fn parse_otpauth_uri(uri_string: &str) -> Option<MfaVaultEntry> {
        let trimmed = uri_string.trim();
        let parsed = Url::parse(trimmed).ok()?;
        if !parsed.scheme().eq_ignore_ascii_case("otpauth") {
            return None;
        }
        if !parsed
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
        {
            return None;
        }

        let mut params: HashMap<String, String> = HashMap::new();
        for (k, v) in parsed.query_pairs() {
            params.insert(k.to_lowercase(), v.into_owned());
        }

        let raw_secret = params.get("secret")?;
        if Self::normalize_base32(raw_secret).is_empty() {
            return None;
        }

        let raw_path = parsed.path().trim_matches('/');
        let decoded_path = percent_decode_utf8(raw_path).unwrap_or_else(|| raw_path.to_string());

        let (issuer, label) = if let Some((prefix, rest)) = decoded_path.split_once(':') {
            let issuer = params
                .get("issuer")
                .cloned()
                .or_else(|| Some(prefix.to_string()));
            let label = rest.trim().to_string();
            (issuer, label)
        } else {
            let issuer = params.get("issuer").cloned();
            let label = if decoded_path.is_empty() {
                "TOTP".to_string()
            } else {
                decoded_path
            };
            (issuer, label)
        };

        let account_email = if label.contains('@') {
            Some(label.clone())
        } else {
            None
        };
        let digits = params
            .get("digits")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(6);
        let period = params
            .get("period")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(30);

        Some(MfaVaultEntry::new(
            label,
            issuer,
            account_email,
            raw_secret,
            digits,
            period,
            None,
        ))
    }

    pub fn build_otpauth_uri(entry: &MfaVaultEntry) -> String {
        let issuer = entry
            .issuer
            .as_deref()
            .map(str::trim)
            .unwrap_or("Antigravity");
        let combined_label = format!("{issuer}:{}", entry.label);
        let enc_label = percent_encode_url_path(&combined_label);
        let enc_issuer = percent_encode_url_query(issuer);
        format!(
            "otpauth://totp/{enc_label}?secret={}&issuer={enc_issuer}&digits={}&period={}",
            entry.secret, entry.digits, entry.period
        )
    }
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1]);
            let lo = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Matches Swift `CharacterSet.urlPathAllowed` (RFC 3986 pchar + `/`).
fn percent_encode_url_path(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let allowed = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.' | b'_' | b'~' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*'
                    | b'+' | b',' | b';' | b'=' | b':' | b'@' | b'/'
            );
        if allowed {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Matches Swift `CharacterSet.urlQueryAllowed` (RFC 3986 query chars, excluding `&` / `=` for param safety).
fn percent_encode_url_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let allowed = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.' | b'_' | b'~' | b'!' | b'$' | b'\'' | b'(' | b')' | b'*' | b'+'
                    | b',' | b';' | b':' | b'@' | b'/' | b'?'
            );
        if allowed {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn default_digits() -> i32 {
    6
}

fn default_period() -> i32 {
    30
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

fn new_uuid_lowercase() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_rfc6238_sha1_test_vector() {
        // RFC 6238 test secret "12345678901234567890" in Base32
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let res8 = TotpGenerator::generate(secret, 8, 30, 59).expect("generate 8-digit");
        assert_eq!(res8.code, "94287082");
        assert_eq!(res8.remaining_seconds, 1);

        let res6 = TotpGenerator::generate(secret, 6, 30, 59).expect("generate 6-digit");
        assert_eq!(res6.code, "287082");
    }

    #[test]
    fn otpauth_parse_and_build_roundtrip() {
        let uri = "otpauth://totp/Google:alice%40example.com?secret=jbsw%20y3dp%20ehpk%203pxp&issuer=Google&digits=6&period=30";
        let entry = TotpGenerator::parse_otpauth_uri(uri).expect("parse otpauth");
        assert_eq!(entry.issuer.as_deref(), Some("Google"));
        assert_eq!(entry.label, "alice@example.com");
        assert_eq!(entry.account_email.as_deref(), Some("alice@example.com"));
        assert_eq!(entry.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(entry.digits, 6);
        assert_eq!(entry.period, 30);

        let rebuilt = TotpGenerator::build_otpauth_uri(&entry);
        let reparsed = TotpGenerator::parse_otpauth_uri(&rebuilt).expect("reparse");
        assert_eq!(reparsed.secret, entry.secret);
        assert_eq!(reparsed.label, entry.label);
        assert_eq!(reparsed.issuer, entry.issuer);
    }
}
