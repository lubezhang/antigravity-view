use std::collections::HashMap;

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

use crate::models::TokenTotals;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPricingRate {
    pub input_per_million: f64,
    /// Thinking tokens are billed at the output rate.
    pub output_per_million: f64,
    pub cache_read_per_million: f64,
    pub cache_write_per_million: f64,
}

impl ModelPricingRate {
    pub const fn new(
        input_per_million: f64,
        output_per_million: f64,
        cache_read_per_million: f64,
        cache_write_per_million: f64,
    ) -> Self {
        Self {
            input_per_million,
            output_per_million,
            cache_read_per_million,
            cache_write_per_million,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCost {
    pub cost_usd: f64,
    pub cache_savings_usd: f64,
}

static DISPLAY_EXACT_MAP: Lazy<HashMap<&'static str, &'static str>> = Lazy::new(|| {
    HashMap::from([
        ("gemini-4-neon", "Gemini 4 Neon"),
        ("gemini-4-carbon", "Gemini 4 Carbon"),
        ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
        ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"),
        ("gemini-4-hydrogen-high", "Gemini 4 Hydrogen (High)"),
        ("gemini-4-hydrogen-xhigh", "Gemini 4 Hydrogen (XHigh)"),
        ("gemini-3.8-flash", "Gemini 3.8 Flash"),
        ("gemini-3.1-pro-low", "Gemini 3.1 Pro (Low)"),
        ("gemini-3.1-pro-high", "Gemini 3.1 Pro (High)"),
        ("gemini-3-pro-low", "Gemini 3 Pro (Low)"),
        ("gemini-3-pro-high", "Gemini 3 Pro (High)"),
        ("gemini-3-flash", "Gemini 3 Flash"),
        ("claude-sonnet-4-5", "Claude Sonnet 4.5"),
        ("claude-sonnet-4-6", "Claude Sonnet 4.6"),
        ("claude-opus-4-5-thinking", "Claude Opus 4.5 (Thinking)"),
        ("claude-opus-4-6", "Claude Opus 4.6"),
        ("gpt-oss-120b-medium", "GPT-OSS 120B (Medium)"),
    ])
});

static BUILTIN_ENUM_MAP: Lazy<HashMap<u64, &'static str>> = Lazy::new(|| {
    HashMap::from([
        (342, "gpt-oss-120b-medium"),
        (1007, "gemini-3-pro-low"),
        (1008, "gemini-3-pro-high"),
        (1012, "claude-sonnet-4-5"),
        (1018, "gemini-3-flash"),
        (1026, "claude-opus-4-5-thinking"),
        (1035, "claude-sonnet-4-6"),
        (1036, "gemini-3.1-pro-low"),
        (1037, "gemini-3.1-pro-high"),
        (1318, "gemini-3.8-flash"),
        (1427, "gemini-4-carbon"),
        (1525, "gemini-4-hydrogen"),
        (1526, "gemini-4-hydrogen-medium"),
        (1527, "gemini-4-hydrogen-high"),
        (1528, "gemini-4-hydrogen-xhigh"),
        (1600, "gemini-4-neon"),
    ])
});

static PLACEHOLDER_MAP: Lazy<HashMap<&'static str, &'static str>> = Lazy::new(|| {
    HashMap::from([
        ("MODEL_PLACEHOLDER_M12", "claude-sonnet-4-5"),
        ("MODEL_PLACEHOLDER_M18", "gemini-3-flash"),
        ("MODEL_PLACEHOLDER_M26", "claude-opus-4-5-thinking"),
        ("MODEL_PLACEHOLDER_M35", "claude-sonnet-4-6"),
        ("MODEL_PLACEHOLDER_M36", "gemini-3.1-pro-low"),
        ("MODEL_PLACEHOLDER_M37", "gemini-3.1-pro-high"),
        ("MODEL_PLACEHOLDER_M318", "gemini-3.8-flash"),
        ("MODEL_PLACEHOLDER_M427", "gemini-4-carbon"),
        ("MODEL_PLACEHOLDER_M525", "gemini-4-hydrogen"),
        ("MODEL_OPENAI_GPT_OSS_120B_MEDIUM", "gpt-oss-120b-medium"),
    ])
});

/// Time-aware pricing table & model metadata matching `TokenPricing.swift`.
pub struct TokenPricing;

impl TokenPricing {
    /// 2026-12-01T00:00:00Z — Gemini 4 Argon / Carbon / Pro-Orchestrator 50% promo end
    pub const TS_DEC1_2026_MS: i64 = 1_796_083_200_000;
    /// 2027-01-01T00:00:00Z — Gemini 3.8 Flash promo end
    pub const TS_JAN1_2027_MS: i64 = 1_798_761_600_000;
    /// 2027-01-12T00:00:00Z — Gemini 4 Neon / Hydrogen cache write billing start
    pub const TS_JAN12_2027_MS: i64 = 1_799_712_000_000;

    pub fn rate(model_id: &str, timestamp_ms: Option<i64>) -> ModelPricingRate {
        let m = model_id.trim().to_lowercase();

        if m.starts_with("claude-opus-5-5") {
            return ModelPricingRate::new(4.00, 20.00, 0.20, 5.00);
        }
        if m.starts_with("claude-opus-4-5") || m.starts_with("claude-opus-4-6") {
            return ModelPricingRate::new(5.00, 25.00, 0.50, 6.25);
        }
        if m.starts_with("claude-opus-4") {
            return ModelPricingRate::new(15.00, 75.00, 1.50, 18.75);
        }
        if m.starts_with("claude-opus-") {
            return ModelPricingRate::new(4.00, 20.00, 0.20, 5.00);
        }
        if m.starts_with("claude-sonnet-5-5") {
            return ModelPricingRate::new(2.00, 10.00, 0.10, 2.50);
        }
        if m.starts_with("claude-sonnet-") {
            return ModelPricingRate::new(3.00, 15.00, 0.30, 3.75);
        }
        if m.starts_with("claude-haiku-") {
            return ModelPricingRate::new(1.00, 5.00, 0.10, 1.25);
        }

        if m.contains("argon") || m.contains("carbon") {
            if let Some(ts) = timestamp_ms {
                if ts < Self::TS_DEC1_2026_MS {
                    return ModelPricingRate::new(2.00, 10.00, 0.10, 0.00);
                }
            }
            return ModelPricingRate::new(4.00, 20.00, 0.20, 0.00);
        }
        if m.contains("neon") {
            if let Some(ts) = timestamp_ms {
                if ts >= Self::TS_JAN12_2027_MS {
                    return ModelPricingRate::new(3.00, 15.00, 0.15, 3.75);
                }
            }
            return ModelPricingRate::new(3.00, 15.00, 0.15, 0.00);
        }
        if m.contains("hydrogen") || m.contains("flash-worker") {
            if let Some(ts) = timestamp_ms {
                if ts >= Self::TS_JAN12_2027_MS {
                    return ModelPricingRate::new(1.50, 7.50, 0.075, 1.875);
                }
            }
            return ModelPricingRate::new(1.50, 7.50, 0.075, 0.00);
        }
        if m.contains("pro-orchestrator") {
            if let Some(ts) = timestamp_ms {
                if ts < Self::TS_DEC1_2026_MS {
                    return ModelPricingRate::new(2.00, 10.00, 0.10, 0.00);
                }
            }
            return ModelPricingRate::new(4.00, 20.00, 0.20, 0.00);
        }
        if m.contains("3.1-pro") || m.contains("3-pro") {
            return ModelPricingRate::new(2.00, 12.00, 0.20, 2.00);
        }
        if m.contains("2.5-pro") {
            return ModelPricingRate::new(1.25, 10.00, 0.125, 1.25);
        }
        if m.contains("2.5-flash-lite") {
            return ModelPricingRate::new(0.10, 0.40, 0.01, 0.10);
        }
        if m.contains("3.1-flash-lite") || m.contains("3-flash-lite") {
            return ModelPricingRate::new(0.25, 1.50, 0.025, 0.25);
        }
        if m.contains("3.8-flash") {
            if let Some(ts) = timestamp_ms {
                if ts >= Self::TS_JAN1_2027_MS {
                    return ModelPricingRate::new(1.50, 7.50, 0.15, 0.00);
                }
            }
            return ModelPricingRate::new(0.75, 3.75, 0.075, 0.00);
        }
        if m.contains("3.1-flash") || m.contains("3-flash") {
            return ModelPricingRate::new(0.50, 3.00, 0.05, 0.50);
        }
        if m.starts_with("gpt-oss-120b") {
            return ModelPricingRate::new(0.15, 0.60, 0.075, 0.15);
        }
        if m.starts_with("gpt-") {
            return ModelPricingRate::new(0.50, 1.50, 0.05, 0.50);
        }
        ModelPricingRate::new(0.30, 2.50, 0.03, 0.30)
    }

    pub fn calculate_cost(
        totals: &TokenTotals,
        model_id: &str,
        timestamp_ms: Option<i64>,
    ) -> TokenCost {
        let r = Self::rate(model_id, timestamp_ms);
        let combined_output = totals.output_tokens.wrapping_add(totals.thinking_tokens) as f64;
        let raw_cost = (totals.input_tokens as f64 * r.input_per_million
            + combined_output * r.output_per_million
            + totals.cache_read_tokens as f64 * r.cache_read_per_million
            + totals.cache_write_tokens as f64 * r.cache_write_per_million)
            / 1_000_000.0;
        let raw_savings = totals.cache_read_tokens as f64
            * (r.input_per_million - r.cache_read_per_million).max(0.0)
            / 1_000_000.0;
        TokenCost {
            cost_usd: Self::round4(raw_cost),
            cache_savings_usd: Self::round4(raw_savings),
        }
    }

    pub fn context_window_limit(model_id: &str) -> u64 {
        let lower = model_id.to_lowercase();
        if lower.starts_with("claude-") {
            return 200_000;
        }
        if lower.starts_with("gpt-") {
            return 128_000;
        }
        256_000
    }

    pub fn provider_name(model_id: &str) -> &'static str {
        let m = model_id.trim().to_lowercase();
        if m.is_empty() || m == "unknown" {
            return "Unknown";
        }
        if m.contains("gemini")
            || m.contains("neon")
            || m.contains("hydrogen")
            || m.contains("carbon")
            || m.contains("argon")
        {
            return "Google / Gemini";
        }
        if m.contains("claude") {
            return "Anthropic / Claude";
        }
        if m.contains("gpt") || m.contains("o1") || m.contains("o3") {
            return "OpenAI";
        }
        "Other"
    }

    pub fn display_name(model_id: &str) -> String {
        let clean = model_id.trim();
        if clean.is_empty() {
            return "Unknown".to_string();
        }
        let m = clean.to_lowercase();
        if m == "unknown" {
            return "Unknown".to_string();
        }
        if let Some(&hit) = DISPLAY_EXACT_MAP.get(m.as_str()) {
            return hit.to_string();
        }

        let tokens: Vec<&str> = m.split(['-', '_']).filter(|s| !s.is_empty()).collect();
        let mut out: Vec<String> = Vec::new();
        let mut suffix: Option<String> = None;

        for (idx, &tok) in tokens.iter().enumerate() {
            if idx + 1 == tokens.len()
                && matches!(tok, "high" | "medium" | "low" | "xhigh" | "thinking")
            {
                suffix = Some(if tok == "xhigh" {
                    "XHigh".to_string()
                } else {
                    capitalize_word(tok)
                });
            } else if tok == "gpt" {
                out.push("GPT".to_string());
            } else if tok == "oss" {
                out.push("OSS".to_string());
            } else if tok == "pro" {
                out.push("Pro".to_string());
            } else if tok.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                out.push(tok.to_uppercase());
            } else {
                out.push(capitalize_word(tok));
            }
        }

        let base = out.join(" ");
        if let Some(suf) = suffix {
            if !base.is_empty() {
                return format!("{base} ({suf})");
            }
        }
        if base.is_empty() {
            clean.to_string()
        } else {
            base
        }
    }

    pub fn resolve_model_id(
        friendly_model: Option<&str>,
        response_model: Option<&str>,
        model_enum: Option<u64>,
        placeholder: Option<&str>,
        dynamic_map: &HashMap<u64, String>,
    ) -> String {
        if let Some(f) = friendly_model.map(str::trim) {
            if !f.is_empty() && !f.starts_with("MODEL_PLACEHOLDER_") {
                return f.to_lowercase();
            }
        }
        if let Some(num) = model_enum {
            if let Some(mapped) = dynamic_map.get(&num) {
                return mapped.to_lowercase();
            }
            if let Some(&built_in) = BUILTIN_ENUM_MAP.get(&num) {
                return built_in.to_string();
            }
        }
        if let Some(r) = response_model.map(str::trim) {
            if !r.is_empty() {
                return r.to_lowercase();
            }
        }
        if let Some(p) = placeholder.map(str::trim) {
            if !p.is_empty() {
                if let Some(&mapped) = PLACEHOLDER_MAP.get(p) {
                    return mapped.to_string();
                }
                return p.to_lowercase();
            }
        }
        if let Some(num) = model_enum {
            if num >= 1000 {
                return format!("model-m{}", num - 1000);
            }
        }
        "unknown".to_string()
    }

    pub fn round4(val: f64) -> f64 {
        if !val.is_finite() || val <= 0.0 {
            return 0.0;
        }
        (val * 10_000.0).round() / 10_000.0
    }
}

fn capitalize_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promotional_cutoffs_and_cost_calculation() {
        let before_dec =
            TokenPricing::rate("gemini-4-carbon", Some(TokenPricing::TS_DEC1_2026_MS - 1));
        let after_dec = TokenPricing::rate("gemini-4-carbon", Some(TokenPricing::TS_DEC1_2026_MS));
        assert_eq!(before_dec.input_per_million, 2.00);
        assert_eq!(after_dec.input_per_million, 4.00);

        let before_jan1 =
            TokenPricing::rate("gemini-3.8-flash", Some(TokenPricing::TS_JAN1_2027_MS - 1));
        let after_jan1 =
            TokenPricing::rate("gemini-3.8-flash", Some(TokenPricing::TS_JAN1_2027_MS));
        assert_eq!(before_jan1.input_per_million, 0.75);
        assert_eq!(after_jan1.input_per_million, 1.50);

        let before_jan12 =
            TokenPricing::rate("gemini-4-neon", Some(TokenPricing::TS_JAN12_2027_MS - 1));
        let after_jan12 =
            TokenPricing::rate("gemini-4-neon", Some(TokenPricing::TS_JAN12_2027_MS));
        assert_eq!(before_jan12.cache_write_per_million, 0.00);
        assert_eq!(after_jan12.cache_write_per_million, 3.75);

        let totals = TokenTotals {
            input_tokens: 1_000_000,
            output_tokens: 500_000,
            thinking_tokens: 500_000,
            cache_read_tokens: 1_000_000,
            cache_write_tokens: 0,
        };
        // Claude Sonnet 4.6: in=3, out=15 (output+thinking = 1M -> $15), cacheRead=0.3 -> total $18.30, savings $2.70
        let cost = TokenPricing::calculate_cost(&totals, "claude-sonnet-4-6", None);
        assert_eq!(cost.cost_usd, 18.3);
        assert_eq!(cost.cache_savings_usd, 2.7);
    }

    #[test]
    fn context_window_and_7_level_resolution() {
        assert_eq!(TokenPricing::context_window_limit("claude-sonnet-4-6"), 200_000);
        assert_eq!(TokenPricing::context_window_limit("gpt-oss-120b-medium"), 128_000);
        assert_eq!(TokenPricing::context_window_limit("gemini-4-neon"), 256_000);

        let mut dyn_map = HashMap::new();
        dyn_map.insert(1999_u64, "Gemini-Custom-X".to_string());

        assert_eq!(
            TokenPricing::resolve_model_id(Some("Claude-Opus-5-5"), None, Some(1600), None, &dyn_map),
            "claude-opus-5-5"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(Some("MODEL_PLACEHOLDER_M12"), None, Some(1999), None, &dyn_map),
            "gemini-custom-x"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(None, None, Some(1600), None, &dyn_map),
            "gemini-4-neon"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(None, Some("Custom-Resp"), None, None, &dyn_map),
            "custom-resp"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(None, None, None, Some("MODEL_PLACEHOLDER_M525"), &dyn_map),
            "gemini-4-hydrogen"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(None, None, Some(1777), None, &dyn_map),
            "model-m777"
        );
        assert_eq!(
            TokenPricing::resolve_model_id(None, None, Some(42), None, &dyn_map),
            "unknown"
        );
    }
}
