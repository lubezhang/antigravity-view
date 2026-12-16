use std::collections::{HashMap, HashSet};

use chrono::Utc;

use crate::domain::token_pricing::TokenPricing;
use crate::models::{
    BenchmarkModelCapacity, ModelUsageBreakdown, QuotaCalibrationResult, TokenMix, TokenTotals,
};
pub use crate::storage::QuotaObservation;

/// Quota Capacity Calibration engine (spike cleaning, Era clustering, monotonic drop, cross-account contamination guard).
pub struct QuotaCalibrationEngine;

impl QuotaCalibrationEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn calibrate_now(
        observations: &[QuotaObservation],
        in_scope_account_ids: &HashSet<String>,
        account_multipliers: &HashMap<String, f64>,
        by_model: &[ModelUsageBreakdown],
        attribution_coverage_ratio: f64,
        window_start_ms: i64,
        window_end_ms: i64,
        current_remaining_fraction_sum: f64,
    ) -> QuotaCalibrationResult {
        Self::calibrate(
            observations,
            in_scope_account_ids,
            account_multipliers,
            by_model,
            attribution_coverage_ratio,
            window_start_ms,
            window_end_ms,
            current_remaining_fraction_sum,
            Utc::now().timestamp_millis(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calibrate(
        observations: &[QuotaObservation],
        in_scope_account_ids: &HashSet<String>,
        account_multipliers: &HashMap<String, f64>,
        by_model: &[ModelUsageBreakdown],
        attribution_coverage_ratio: f64,
        window_start_ms: i64,
        window_end_ms: i64,
        current_remaining_fraction_sum: f64,
        now_ms: i64,
    ) -> QuotaCalibrationResult {
        let is_attributed = attribution_coverage_ratio >= 0.5;
        let attribution_mode = if is_attributed {
            "attributed".to_string()
        } else {
            "local_pool".to_string()
        };
        let span_ms = (window_end_ms - window_start_ms).max(0);
        let allow_short_slice = span_ms <= 24 * 3600 * 1000;

        // Separate in-scope vs out-of-scope observations within [window_start_ms, window_end_ms]
        let mut in_scope_obs: Vec<&QuotaObservation> = Vec::new();
        let mut out_of_scope_obs: Vec<&QuotaObservation> = Vec::new();
        for obs in observations {
            if obs.observed_at >= window_start_ms && obs.observed_at <= window_end_ms {
                if in_scope_account_ids.contains(&obs.account_id) {
                    in_scope_obs.push(obs);
                } else {
                    out_of_scope_obs.push(obs);
                }
            }
        }

        let wk_min = if allow_short_slice { 2 } else { 4 };
        let h5_min = if allow_short_slice { 2 } else { 3 };

        let tot_wk = Self::aggregate_drop_refs(
            &in_scope_obs,
            "gemini-weekly",
            3600,
            wk_min,
            account_multipliers,
        );
        let tot_5h = Self::aggregate_drop_refs(
            &in_scope_obs,
            "gemini-5h",
            600,
            h5_min,
            account_multipliers,
        );
        let tp_wk = Self::aggregate_drop_refs(
            &in_scope_obs,
            "3p-weekly",
            3600,
            wk_min,
            account_multipliers,
        );
        let tp_5h = Self::aggregate_drop_refs(
            &in_scope_obs,
            "3p-5h",
            600,
            h5_min,
            account_multipliers,
        );

        let mut contaminated = false;
        if !is_attributed && !out_of_scope_obs.is_empty() {
            let empty_mult = HashMap::new();
            let out_wk = Self::aggregate_drop_refs(
                &out_of_scope_obs,
                "gemini-weekly",
                3600,
                2,
                &empty_mult,
            );
            let out_5h = Self::aggregate_drop_refs(
                &out_of_scope_obs,
                "gemini-5h",
                600,
                2,
                &empty_mult,
            );
            // Ignore tiny 1-4% jitter on out-of-scope (e.g. free) accounts when paid pool has dominant signal.
            let wk_threshold = (tot_wk * 0.15).max(5.0);
            let h5_threshold = (tot_5h * 0.15).max(5.0);
            if out_wk >= wk_threshold || out_5h >= h5_threshold {
                contaminated = true;
            }
        }

        // Partition spend between Gemini shared pool (excluding standalone Carbon) and 3P (Claude/GPT-OSS) pool
        let mut gemini_cost = 0.0;
        let mut third_party_cost = 0.0;
        let mut gemini_totals = TokenTotals::default();

        for item in by_model {
            let lower = item.model_id.to_lowercase();
            if lower.starts_with("claude-")
                || lower == "gpt-oss-120b-medium"
                || lower.starts_with("3p")
            {
                third_party_cost += item.estimated_cost_usd;
            } else if (lower.starts_with("gemini-") || lower.contains("orchestrator"))
                && !lower.contains("carbon")
            {
                gemini_cost += item.estimated_cost_usd;
                gemini_totals.add(&item.exact);
            }
        }

        let est_weekly_usd = if tot_wk > 0.0 && !contaminated {
            Some(gemini_cost / tot_wk * 100.0)
        } else {
            None
        };
        let est_5h_usd = if tot_5h > 0.0 && !contaminated {
            Some(gemini_cost / tot_5h * 100.0)
        } else {
            None
        };
        let proj_weekly_from_5h = est_5h_usd.map(|v| v * 4.0);

        let best_weekly_usd = if contaminated {
            None
        } else if tot_wk >= 10.0 {
            est_weekly_usd
        } else if tot_5h >= 15.0 {
            proj_weekly_from_5h
        } else {
            est_weekly_usd
        };

        let best_5h_usd = if contaminated {
            None
        } else {
            est_5h_usd.or_else(|| best_weekly_usd.map(|v| v / 4.0))
        };

        let est_tp_weekly_usd = if tp_wk > 0.0 && !contaminated {
            Some(third_party_cost / tp_wk * 100.0)
        } else {
            None
        };
        let est_tp_5h_usd = if tp_5h > 0.0 && !contaminated {
            Some(third_party_cost / tp_5h * 100.0)
        } else {
            None
        };

        let best_tp_weekly_usd = if contaminated {
            None
        } else if tp_wk >= 10.0 {
            est_tp_weekly_usd
        } else if tp_5h >= 15.0 {
            est_tp_5h_usd.map(|v| v * 4.0)
        } else {
            est_tp_weekly_usd
        };

        let best_tp_5h_usd = if contaminated {
            None
        } else {
            est_tp_5h_usd.or_else(|| best_tp_weekly_usd.map(|v| v / 4.0))
        };

        let mix_observed = gemini_totals.total_tokens() >= 500_000;
        let token_mix = if mix_observed {
            let denom = gemini_totals.total_tokens() as f64;
            TokenMix {
                input: gemini_totals.input_tokens as f64 / denom,
                output: gemini_totals
                    .output_tokens
                    .wrapping_add(gemini_totals.thinking_tokens) as f64
                    / denom,
                cache_read: gemini_totals.cache_read_tokens as f64 / denom,
                cache_write: gemini_totals.cache_write_tokens as f64 / denom,
            }
        } else {
            TokenMix::default()
        };

        let price_ts = if window_end_ms >= now_ms - 3_600_000 {
            now_ms
        } else {
            (window_start_ms + window_end_ms) / 2
        };

        let benchmark_specs: [(&str, &str); 3] = [
            ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
            ("gemini-4-neon", "Gemini 4 Neon"),
            ("gemini-4-carbon", "Gemini 4 Carbon"),
        ];

        let benchmarks: Vec<BenchmarkModelCapacity> = benchmark_specs
            .iter()
            .map(|&(id, name)| {
                let r = TokenPricing::rate(id, Some(price_ts));
                let blended = token_mix.input * r.input_per_million
                    + token_mix.output * r.output_per_million
                    + token_mix.cache_read * r.cache_read_per_million
                    + token_mix.cache_write * r.cache_write_per_million;
                let full_weekly = if blended > 0.0 {
                    best_weekly_usd.map(|w| w / blended * 1_000_000.0)
                } else {
                    None
                };
                let full_5h = if blended > 0.0 {
                    best_5h_usd.map(|h| h / blended * 1_000_000.0)
                } else {
                    None
                };
                let remaining = full_weekly.map(|fw| fw * current_remaining_fraction_sum);
                BenchmarkModelCapacity {
                    model_id: id.to_string(),
                    display_name: name.to_string(),
                    blended_usd_per_million: blended,
                    full_weekly_tokens: full_weekly,
                    full_five_hour_tokens: full_5h,
                    remaining_tokens: remaining,
                }
            })
            .collect();

        let confidence = if contaminated {
            "low"
        } else if tot_wk >= 40.0 {
            "high"
        } else if tot_wk >= 10.0 || tot_5h >= 40.0 {
            "medium"
        } else {
            "low"
        }
        .to_string();

        QuotaCalibrationResult {
            attribution_mode,
            cross_account_contaminated: contaminated,
            confidence,
            weekly_drop: tot_wk,
            five_hour_drop: tot_5h,
            gemini_cost_usd: gemini_cost,
            third_party_cost_usd: third_party_cost,
            best_weekly_usd,
            best_five_hour_usd: best_5h_usd,
            mix_is_observed: mix_observed,
            token_mix,
            benchmarks,
            calibration_span_hours: span_ms as f64 / 3_600_000.0,
            third_party_weekly_drop: tp_wk,
            third_party_five_hour_drop: tp_5h,
            best_third_party_weekly_usd: best_tp_weekly_usd,
            best_third_party_five_hour_usd: best_tp_5h_usd,
        }
    }

    /// Clean single-point spikes (`rem >= 99` surrounded by `< 95` within same reset cycle).
    pub fn clean_spike_points(sorted: &[QuotaObservation]) -> Vec<QuotaObservation> {
        let refs: Vec<&QuotaObservation> = sorted.iter().collect();
        Self::clean_spike_point_refs(&refs)
            .into_iter()
            .cloned()
            .collect()
    }

    fn clean_spike_point_refs<'a>(sorted: &[&'a QuotaObservation]) -> Vec<&'a QuotaObservation> {
        if sorted.len() < 5 {
            return sorted.to_vec();
        }
        let mut sorted_rems: Vec<i32> = sorted.iter().map(|o| o.remaining).collect();
        sorted_rems.sort_unstable();
        let median = sorted_rems[sorted_rems.len() / 2];
        if median >= 95 {
            return sorted.to_vec();
        }

        let twelve_hours_ms: i64 = 12 * 3600 * 1000;
        let mut out: Vec<&'a QuotaObservation> = Vec::with_capacity(sorted.len());
        for i in 0..sorted.len() {
            let cur = sorted[i];
            if i > 0
                && i + 1 < sorted.len()
                && cur.remaining >= 99
                && sorted[i - 1].remaining < 95
                && sorted[i + 1].remaining < 95
            {
                let prev_rst = sorted[i - 1].reset_at.unwrap_or(0);
                let cur_rst = cur.reset_at.unwrap_or(0);
                if (cur_rst - prev_rst).abs() <= twelve_hours_ms {
                    continue;
                }
            }
            out.push(cur);
        }
        out
    }

    /// Monotonic floor drop calculation grouped by `(accountId, resetBucket)`, weighted by account tier capacity multiplier.
    pub fn aggregate_drop(
        observations: &[QuotaObservation],
        metric: &str,
        bucket_sec: i64,
        min_points: usize,
        account_multipliers: &HashMap<String, f64>,
    ) -> f64 {
        let refs: Vec<&QuotaObservation> = observations.iter().collect();
        Self::aggregate_drop_refs(&refs, metric, bucket_sec, min_points, account_multipliers)
    }

    fn aggregate_drop_refs(
        observations: &[&QuotaObservation],
        metric: &str,
        bucket_sec: i64,
        min_points: usize,
        account_multipliers: &HashMap<String, f64>,
    ) -> f64 {
        let mut by_account: HashMap<&str, Vec<&QuotaObservation>> = HashMap::new();
        for &obs in observations {
            if obs.metric == metric {
                by_account
                    .entry(obs.account_id.as_str())
                    .or_default()
                    .push(obs);
            }
        }

        let mut total_drop = 0.0;
        for (account_id, acc_points) in by_account {
            let weight = account_multipliers
                .get(account_id)
                .copied()
                .unwrap_or(1.0)
                .max(0.0);
            if weight <= 0.0 {
                continue;
            }

            let mut by_bucket: HashMap<i64, Vec<&QuotaObservation>> = HashMap::new();
            for obs in acc_points {
                let bucket_key = match obs.reset_at {
                    None => 0,
                    Some(rst) => {
                        let sec = rst / 1000;
                        ((sec as f64) / (bucket_sec as f64)).round() as i64 * bucket_sec
                    }
                };
                by_bucket.entry(bucket_key).or_default().push(obs);
            }

            for (_, mut bucket_points) in by_bucket {
                bucket_points.sort_by_key(|o| o.observed_at);
                let cleaned = Self::clean_spike_point_refs(&bucket_points);
                if cleaned.len() < min_points {
                    continue;
                }
                let mut floor_val = cleaned[0].remaining;
                for pt in &cleaned[1..] {
                    if pt.remaining < floor_val {
                        let diff = floor_val - pt.remaining;
                        if diff >= 1 {
                            total_drop += diff as f64 * weight;
                        }
                        floor_val = pt.remaining;
                    }
                }
            }
        }
        total_drop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_weighting_and_carbon_exclusion() {
        let now_ms: i64 = 1_797_300_000_000;
        let start_ms = now_ms - 24 * 3_600_000;
        let rst_5h = now_ms + 2 * 3_600_000;

        let obs = vec![
            QuotaObservation::new("antigravity", "pro1", 1, "gemini-5h", "5h", start_ms + 1000, 100, Some(rst_5h)),
            QuotaObservation::new("antigravity", "pro1", 1, "gemini-5h", "5h", start_ms + 5000, 50, Some(rst_5h)),
            QuotaObservation::new("antigravity", "ultra1", 1, "gemini-5h", "5h", start_ms + 1000, 100, Some(rst_5h)),
            QuotaObservation::new("antigravity", "ultra1", 1, "gemini-5h", "5h", start_ms + 5000, 90, Some(rst_5h)),
        ];

        let by_model = vec![
            ModelUsageBreakdown {
                model_id: "gemini-4-neon".to_string(),
                exact: TokenTotals {
                    input_tokens: 600_000,
                    ..TokenTotals::default()
                },
                estimated_output_tokens: 0,
                turn_count: 1,
                estimated_cost_usd: 15.0,
                cache_savings_usd: 0.0,
            },
            ModelUsageBreakdown {
                model_id: "gemini-4-carbon".to_string(),
                exact: TokenTotals {
                    input_tokens: 500_000,
                    ..TokenTotals::default()
                },
                estimated_output_tokens: 0,
                turn_count: 1,
                estimated_cost_usd: 50.0,
                cache_savings_usd: 0.0,
            },
        ];

        let in_scope: HashSet<String> = ["pro1".to_string(), "ultra1".to_string()].into();
        let mults: HashMap<String, f64> =
            [("pro1".to_string(), 1.0), ("ultra1".to_string(), 5.0)].into();

        let cal = QuotaCalibrationEngine::calibrate(
            &obs,
            &in_scope,
            &mults,
            &by_model,
            1.0,
            start_ms,
            now_ms,
            1.0,
            now_ms,
        );

        assert!((cal.five_hour_drop - 100.0).abs() < 0.01);
        assert!((cal.gemini_cost_usd - 15.0).abs() < 0.01);
        assert!((cal.best_five_hour_usd.unwrap_or(0.0) - 15.0).abs() < 0.01);
        assert!((cal.calibration_span_hours - 24.0).abs() < 0.01);
        assert!(cal.mix_is_observed);
        assert_eq!(cal.benchmarks.len(), 3);
        assert_eq!(cal.confidence, "medium");
    }

    #[test]
    fn spike_cleaning_removes_single_point_spike() {
        let rst = 1_800_000_000_000_i64;
        let pts = vec![
            QuotaObservation::new("antigravity", "a1", 1, "gemini-5h", "5h", 1000, 90, Some(rst)),
            QuotaObservation::new("antigravity", "a1", 1, "gemini-5h", "5h", 2000, 80, Some(rst)),
            QuotaObservation::new("antigravity", "a1", 1, "gemini-5h", "5h", 3000, 100, Some(rst)),
            QuotaObservation::new("antigravity", "a1", 1, "gemini-5h", "5h", 4000, 70, Some(rst)),
            QuotaObservation::new("antigravity", "a1", 1, "gemini-5h", "5h", 5000, 60, Some(rst)),
        ];
        let cleaned = QuotaCalibrationEngine::clean_spike_points(&pts);
        assert_eq!(cleaned.len(), 4);
        assert!(cleaned.iter().all(|p| p.remaining < 99));
    }
}
