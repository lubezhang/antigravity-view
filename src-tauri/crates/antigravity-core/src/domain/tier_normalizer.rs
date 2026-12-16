use std::collections::HashMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TierClass {
    Free,
    Pro,
    Ultra,
    Unknown,
}

/// Alias matching Swift's `NormalizedTierClass` naming.
pub type NormalizedTierClass = TierClass;

impl TierClass {
    pub const ALL: &'static [Self] = &[Self::Free, Self::Pro, Self::Ultra, Self::Unknown];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Free => "FREE",
            Self::Pro => "PRO",
            Self::Ultra => "ULTRA",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedTier {
    pub tier_class: TierClass,
    pub label: String,
}

impl NormalizedTier {
    pub fn new(tier_class: TierClass, label: impl Into<String>) -> Self {
        Self {
            tier_class,
            label: label.into(),
        }
    }

    pub fn is_plus(&self) -> bool {
        self.label.eq_ignore_ascii_case("PLUS")
    }

    /// 套餐排序优先级：Ultra (0) < Pro (1) < Plus (2) < Free (3) < Unknown (4)。
    pub fn sort_rank(&self) -> i32 {
        match self.tier_class {
            TierClass::Ultra => 0,
            TierClass::Pro => {
                if self.is_plus() {
                    2
                } else {
                    1
                }
            }
            TierClass::Free => 3,
            TierClass::Unknown => 4,
        }
    }
}

static EXACT_MAP: Lazy<HashMap<&'static str, (TierClass, &'static str)>> = Lazy::new(|| {
    HashMap::from([
        ("g1-ultra-lite-tier", (TierClass::Ultra, "ULTRA 5X")),
        ("g1-ultra-lite", (TierClass::Ultra, "ULTRA 5X")),
        ("ultra-lite", (TierClass::Ultra, "ULTRA 5X")),
        ("g1-ultra-tier", (TierClass::Ultra, "ULTRA 20X")),
        ("g1-ultra", (TierClass::Ultra, "ULTRA 20X")),
        ("gcp-ge-ultra-tier", (TierClass::Ultra, "ULTRA")),
        ("ws-ai-ultra-business-tier", (TierClass::Ultra, "ULTRA")),
        ("ultra-tier", (TierClass::Ultra, "ULTRA")),
        ("ultra", (TierClass::Ultra, "ULTRA")),
        ("gcp-ge-edu-pro-tier", (TierClass::Pro, "EDU PRO")),
        ("gcp-ge-edu-pro-emerging-tier", (TierClass::Pro, "EDU PRO")),
        ("edu-pro", (TierClass::Pro, "EDU PRO")),
        ("gdp-premium-tier", (TierClass::Pro, "PREMIUM")),
        ("gdp-premium", (TierClass::Pro, "PREMIUM")),
        ("premium", (TierClass::Pro, "PREMIUM")),
        ("g1-pro-tier", (TierClass::Pro, "PRO")),
        ("g1-pro", (TierClass::Pro, "PRO")),
        ("pro-tier", (TierClass::Pro, "PRO")),
        ("pro", (TierClass::Pro, "PRO")),
        ("g1-plus-tier", (TierClass::Pro, "PLUS")),
        ("g1-plus", (TierClass::Pro, "PLUS")),
        ("gcp-ge-plus-tier", (TierClass::Pro, "PLUS")),
        ("plus-tier", (TierClass::Pro, "PLUS")),
        ("plus", (TierClass::Pro, "PLUS")),
        ("free-tier", (TierClass::Free, "FREE")),
        ("free", (TierClass::Free, "FREE")),
        ("standard-tier", (TierClass::Free, "FREE")),
        ("standard", (TierClass::Free, "FREE")),
        ("cs-standard-tier", (TierClass::Free, "FREE")),
        ("gcp-standard-tier", (TierClass::Free, "FREE")),
        ("gcp-ge-standard-tier", (TierClass::Free, "FREE")),
        ("gcp-ge-standard-emerging-tier", (TierClass::Free, "FREE")),
        ("legacy-tier", (TierClass::Free, "FREE")),
        ("legacy", (TierClass::Free, "FREE")),
        ("unlicensed-tier", (TierClass::Free, "FREE")),
        ("unlicensed", (TierClass::Free, "FREE")),
        ("gcp-enterprise-tier", (TierClass::Pro, "ENTERPRISE")),
        ("enterprise-agent-tier", (TierClass::Pro, "ENTERPRISE")),
        ("enterprise-tier", (TierClass::Pro, "ENTERPRISE")),
        ("enterprise", (TierClass::Pro, "ENTERPRISE")),
        ("ge-business-tier", (TierClass::Pro, "BUSINESS")),
        ("business-tier", (TierClass::Pro, "BUSINESS")),
        ("business", (TierClass::Pro, "BUSINESS")),
        ("ge-business-trial-tier", (TierClass::Pro, "TRIAL")),
        ("trial-tier", (TierClass::Pro, "TRIAL")),
        ("trial", (TierClass::Pro, "TRIAL")),
        ("agy-business-paygo-tier", (TierClass::Pro, "PAYGO")),
        ("gcp-ge-paygo-tier", (TierClass::Pro, "PAYGO")),
        ("paygo-tier", (TierClass::Pro, "PAYGO")),
        ("paygo", (TierClass::Pro, "PAYGO")),
        ("gcp-ge-edu-tier", (TierClass::Pro, "EDU")),
        ("gcp-ge-edu-emerging-tier", (TierClass::Pro, "EDU")),
        ("edu-tier", (TierClass::Pro, "EDU")),
        ("edu", (TierClass::Pro, "EDU")),
        ("gcp-ge-frontline-worker-tier", (TierClass::Pro, "FRONTLINE")),
        ("gcp-ge-frontline-starter-tier", (TierClass::Pro, "FRONTLINE")),
        ("googler-tier", (TierClass::Pro, "GOOGLER")),
        ("googler-dogfood-tier", (TierClass::Pro, "GOOGLER")),
        ("aida-tier", (TierClass::Free, "AIDA")),
    ])
});

static RE_NON_ALNUM: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static RE_STRIP_PREFIX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?:antigravity|google-one-ai|google-one|google-ai|g1)-").unwrap()
});
static RE_STRIP_SUFFIX: Lazy<Regex> = Lazy::new(|| Regex::new(r"-tier$").unwrap());
static RE_ULTRA_5X: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|-)ultra-(?:lite|5x)(?:-|$)").unwrap());
static RE_ULTRA_20X: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|-)ultra-20x(?:-|$)").unwrap());
static RE_ULTRA: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|-)ultra(?:-|$)").unwrap());
static RE_PRO: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|-)pro(?:-|$)").unwrap());
static RE_PLUS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|-)plus(?:-|$)").unwrap());
static RE_FREE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|-)(?:free|standard|legacy|unlicensed)(?:-|$)").unwrap());

/// Exact tier normalization rules matching `cockpit-tools/src/utils/account.ts` and `TierNormalizer.swift`.
pub struct TierNormalizer;

impl TierNormalizer {
    pub fn normalize(raw_tier: Option<&str>) -> NormalizedTier {
        let Some(raw) = raw_tier.map(str::trim) else {
            return NormalizedTier::new(TierClass::Unknown, "—");
        };
        if raw.is_empty() || raw.eq_ignore_ascii_case("unknown") {
            return NormalizedTier::new(TierClass::Unknown, "—");
        }

        let lower = raw.to_lowercase();
        let slug = RE_NON_ALNUM
            .replace_all(&lower, "-")
            .trim_matches('-')
            .to_string();
        let without_prefix = RE_STRIP_PREFIX.replace(&slug, "");
        let stripped = RE_STRIP_SUFFIX.replace(&without_prefix, "").into_owned();

        if let Some(&(tier_class, label)) = EXACT_MAP.get(slug.as_str()) {
            return NormalizedTier::new(tier_class, label);
        }
        if let Some(&(tier_class, label)) = EXACT_MAP.get(stripped.as_str()) {
            return NormalizedTier::new(tier_class, label);
        }

        let targets = [slug.as_str(), stripped.as_str()];
        if targets.iter().any(|t| RE_ULTRA_5X.is_match(t)) {
            return NormalizedTier::new(TierClass::Ultra, "ULTRA 5X");
        }
        if targets.iter().any(|t| RE_ULTRA_20X.is_match(t)) {
            return NormalizedTier::new(TierClass::Ultra, "ULTRA 20X");
        }
        if targets.iter().any(|t| RE_ULTRA.is_match(t)) {
            return NormalizedTier::new(TierClass::Ultra, "ULTRA");
        }
        if targets.iter().any(|t| RE_PRO.is_match(t)) {
            return NormalizedTier::new(TierClass::Pro, "PRO");
        }
        if targets.iter().any(|t| RE_PLUS.is_match(t)) {
            return NormalizedTier::new(TierClass::Pro, "PLUS");
        }
        if targets.iter().any(|t| RE_FREE.is_match(t)) {
            return NormalizedTier::new(TierClass::Free, "FREE");
        }

        NormalizedTier::new(TierClass::Unknown, raw)
    }

    pub fn is_valid_tier_string(raw: Option<&str>) -> bool {
        let Some(trimmed) = raw.map(str::trim) else {
            return false;
        };
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("unknown")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_regex_normalization() {
        assert_eq!(
            TierNormalizer::normalize(Some("G1_ULTRA_LITE_TIER")),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 5X")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("G1_ULTRA_TIER")),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 20X")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("Google AI Ultra 5x")),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 5X")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("Google One AI Ultra 20x")),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 20X")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("g1-pro-tier")),
            NormalizedTier::new(TierClass::Pro, "PRO")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("standard-tier")),
            NormalizedTier::new(TierClass::Free, "FREE")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("aida-tier")),
            NormalizedTier::new(TierClass::Free, "AIDA")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("gcp-ge-frontline-worker-tier")),
            NormalizedTier::new(TierClass::Pro, "FRONTLINE")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("unknown")),
            NormalizedTier::new(TierClass::Unknown, "—")
        );
        assert_eq!(
            TierNormalizer::normalize(None),
            NormalizedTier::new(TierClass::Unknown, "—")
        );
        assert_eq!(
            TierNormalizer::normalize(Some("Custom Plan X")),
            NormalizedTier::new(TierClass::Unknown, "Custom Plan X")
        );
    }

    #[test]
    fn sort_rank_ordering_and_validity() {
        let ultra = TierNormalizer::normalize(Some("g1-ultra-tier"));
        let pro = TierNormalizer::normalize(Some("g1-pro-tier"));
        let plus = TierNormalizer::normalize(Some("g1-plus-tier"));
        let free = TierNormalizer::normalize(Some("free-tier"));
        let unk = TierNormalizer::normalize(None);

        assert!(plus.is_plus());
        assert!(!pro.is_plus());
        assert_eq!(ultra.sort_rank(), 0);
        assert_eq!(pro.sort_rank(), 1);
        assert_eq!(plus.sort_rank(), 2);
        assert_eq!(free.sort_rank(), 3);
        assert_eq!(unk.sort_rank(), 4);

        assert!(!TierNormalizer::is_valid_tier_string(None));
        assert!(!TierNormalizer::is_valid_tier_string(Some("   ")));
        assert!(!TierNormalizer::is_valid_tier_string(Some("UNKNOWN")));
        assert!(TierNormalizer::is_valid_tier_string(Some("g1-pro-tier")));

        let json = serde_json::to_string(&ultra).unwrap();
        assert!(json.contains("\"tierClass\":\"ULTRA\""));
        assert!(json.contains("\"label\":\"ULTRA 20X\""));
    }
}
