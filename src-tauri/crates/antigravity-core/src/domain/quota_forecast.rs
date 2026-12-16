use std::cmp::Ordering;
use std::collections::HashMap;

use chrono::{DateTime, Local, TimeZone, Utc};

use crate::domain::quota_projection::QuotaProjection;
use crate::domain::tier_normalizer::{TierClass, TierNormalizer};
use crate::models::{
    Account, ForecastAccountContribution, ForecastCoverageStatus, ForecastDay, ForecastSlot,
    ModelUsageBreakdown, ProQuotaForecastResult, QuotaCalibrationResult,
};

const TOKEN_EPSILON: f64 = 0.0001;
const DAY_MS: i64 = 24 * 3600 * 1000;
const FIVE_HOURS_MS: i64 = 5 * 3600 * 1000;

struct AccountBudget {
    account_id: String,
    email: String,
    weekly_rem: f64,
    weekly_reset_at: Option<i64>,
    short_rem: f64,
    short_reset_at: Option<i64>,
}

impl AccountBudget {
    fn next_binding_reset(&self) -> i64 {
        if self.weekly_rem < self.short_rem {
            self.weekly_reset_at.unwrap_or(i64::MAX)
        } else if (self.weekly_rem - self.short_rem).abs() <= TOKEN_EPSILON {
            self.weekly_reset_at
                .unwrap_or(i64::MAX)
                .min(self.short_reset_at.unwrap_or(i64::MAX))
        } else {
            self.short_reset_at.unwrap_or(i64::MAX)
        }
    }
}

struct ResetEvent {
    at_ms: i64,
    account_index: usize,
    is_weekly: bool,
}

/// Compute local midnight (start of day) in UTC milliseconds for `now_ms`.
pub fn local_start_of_day_ms(now_ms: i64) -> i64 {
    let Some(utc) = DateTime::from_timestamp_millis(now_ms) else {
        return now_ms - now_ms.rem_euclid(DAY_MS);
    };
    let local = utc.with_timezone(&Local);
    if let Some(naive_midnight) = local.date_naive().and_hms_opt(0, 0, 0) {
        if let Some(dt) = Local.from_local_datetime(&naive_midnight).earliest() {
            return dt.timestamp_millis();
        }
    }
    now_ms - now_ms.rem_euclid(DAY_MS)
}

/// Event-driven 14-day Pro Quota Coverage Forecast engine matching `QuotaForecastEngine.swift`.
pub struct QuotaForecastEngine;

impl QuotaForecastEngine {
    pub fn forecast_14_days_now(
        accounts: &[Account],
        calibration: &QuotaCalibrationResult,
        by_model_14d: &[ModelUsageBreakdown],
    ) -> ProQuotaForecastResult {
        Self::forecast_14_days(
            accounts,
            calibration,
            by_model_14d,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn forecast_14_days(
        accounts: &[Account],
        calibration: &QuotaCalibrationResult,
        by_model_14d: &[ModelUsageBreakdown],
        now_ms: i64,
    ) -> ProQuotaForecastResult {
        let start_of_today_ms = local_start_of_day_ms(now_ms);
        Self::forecast_14_days_with_day_start(
            accounts,
            calibration,
            by_model_14d,
            now_ms,
            start_of_today_ms,
        )
    }

    pub fn forecast_14_days_with_day_start(
        accounts: &[Account],
        calibration: &QuotaCalibrationResult,
        by_model_14d: &[ModelUsageBreakdown],
        now_ms: i64,
        start_of_today_ms: i64,
    ) -> ProQuotaForecastResult {
        let next_midnight_ms = start_of_today_ms + DAY_MS;

        let unavailable = |reason: &str| ProQuotaForecastResult {
            generated_at_ms: now_ms,
            next_refresh_at_ms: next_midnight_ms,
            daily_demand_tokens: 0.0,
            estimated_weekly_pool_tokens: 0.0,
            estimated_short_pool_tokens: 0.0,
            eligible_account_count: 0,
            days: Vec::new(),
            unavailable_reason: Some(reason.to_string()),
        };

        // Preconditions from historical 14d calibration
        if calibration.attribution_mode != "attributed"
            || !calibration.mix_is_observed
            || calibration.weekly_drop < 10.0
            || calibration.five_hour_drop < 15.0
        {
            return unavailable(
                "需要更多归因历史配额与 Token 样本（近 14 天周降幅 ≥10%、5h 降幅 ≥15%、≥50 万 Token）",
            );
        }

        // Exclude standalone Carbon pool
        let mut shared_spend = 0.0;
        let mut shared_tokens: u64 = 0;
        for m in by_model_14d {
            let lower = m.model_id.to_lowercase();
            if lower.starts_with("gemini-") && !lower.contains("carbon") {
                shared_spend += m.estimated_cost_usd;
                shared_tokens = shared_tokens.wrapping_add(m.exact.total_tokens());
            }
        }
        let hydrogen_bench = calibration
            .benchmarks
            .iter()
            .find(|b| b.model_id == "gemini-4-hydrogen");
        let Some(hydrogen_bench) = hydrogen_bench else {
            return unavailable("近 14 天非 Carbon Gemini 共享池消费不足 50 万 Token");
        };
        if shared_tokens < 500_000 || hydrogen_bench.blended_usd_per_million <= 0.0 {
            return unavailable("近 14 天非 Carbon Gemini 共享池消费不足 50 万 Token");
        }

        let equivalent_tokens =
            shared_spend / hydrogen_bench.blended_usd_per_million * 1_000_000.0;
        let daily_demand = equivalent_tokens / 14.0;
        let est_weekly_pool = equivalent_tokens * 100.0 / calibration.weekly_drop;
        let est_short_pool = equivalent_tokens * 100.0 / calibration.five_hour_drop;

        // Read eligible Pro non-GCP-ToS accounts with fresh (<5h) windows
        let mut budgets: Vec<AccountBudget> = Vec::new();
        let mut unconfirmed_found = false;

        for acc in accounts {
            if acc.disabled || acc.pending_oauth {
                continue;
            }
            let Some(q) = acc.quota.as_ref() else {
                continue;
            };
            if q.is_forbidden || q.quota_data_stale || acc.quota_error.is_some() {
                continue;
            }
            let tier = TierNormalizer::normalize(q.subscription_tier.as_deref());
            if tier.tier_class != TierClass::Pro || q.is_gcp_tos || acc.token.is_gcp_tos {
                continue;
            }

            let observed_ms = q.quota_summary_updated_at.unwrap_or(q.last_updated) * 1000;
            if observed_ms < now_ms - FIVE_HOURS_MS || observed_ms > now_ms + 60_000 {
                unconfirmed_found = true;
                continue;
            }

            let windows: Vec<_> = q
                .quota_summary_groups
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .flat_map(|g| g.windows.iter())
                .collect();

            let wk_win = windows.iter().copied().find(|w| {
                let id = w.id.to_lowercase();
                id == "gemini:weekly" || id == "gemini-weekly"
            });
            let h5_win = windows.iter().copied().find(|w| {
                let id = w.id.to_lowercase();
                id == "gemini:5h" || id == "gemini-5h"
            });

            let (Some(wk), Some(h5)) = (wk_win, h5_win) else {
                unconfirmed_found = true;
                continue;
            };

            let wk_rst = QuotaProjection::parse_rfc3339_ms(&wk.reset_time);
            let h5_rst = QuotaProjection::parse_rfc3339_ms(&h5.reset_time);
            if wk_rst.is_some_and(|r| r <= now_ms) || h5_rst.is_some_and(|r| r <= now_ms) {
                unconfirmed_found = true;
                continue;
            }

            let wk_frac = if wk.summary_exhausted == Some(true) {
                0.0
            } else {
                wk.percentage as f64 / 100.0
            };
            let h5_frac = if h5.summary_exhausted == Some(true) {
                0.0
            } else {
                h5.percentage as f64 / 100.0
            };

            budgets.push(AccountBudget {
                account_id: acc.id.clone(),
                email: acc.email.clone(),
                weekly_rem: wk_frac * est_weekly_pool,
                weekly_reset_at: wk_rst,
                short_rem: h5_frac * est_short_pool,
                short_reset_at: h5_rst,
            });
        }

        if budgets.is_empty() {
            return unavailable("没有近期刷新过（5 小时内）的可用 Pro 账号");
        }

        // Collect all known reset events sorted ascending
        let mut events: Vec<ResetEvent> = Vec::new();
        for (idx, b) in budgets.iter().enumerate() {
            if let Some(r) = b.weekly_reset_at {
                events.push(ResetEvent {
                    at_ms: r,
                    account_index: idx,
                    is_weekly: true,
                });
            }
            if let Some(r) = b.short_reset_at {
                events.push(ResetEvent {
                    at_ms: r,
                    account_index: idx,
                    is_weekly: false,
                });
            }
        }
        events.sort_by_key(|e| e.at_ms);

        let mut event_cursor: usize = 0;
        let mut later_quota_unknown = unconfirmed_found
            || budgets
                .iter()
                .any(|b| b.weekly_reset_at.is_none() || b.short_reset_at.is_none());

        let allocate = |budgets: &mut [AccountBudget],
                        demand: f64,
                        day_contribs: &mut HashMap<String, f64>|
         -> f64 {
            let mut remaining_need = demand;
            let mut order: Vec<usize> = (0..budgets.len()).collect();
            order.sort_by(|&lhs, &rhs| {
                let la = budgets[lhs].next_binding_reset();
                let ra = budgets[rhs].next_binding_reset();
                la.cmp(&ra)
                    .then_with(|| budgets[lhs].account_id.cmp(&budgets[rhs].account_id))
            });
            for idx in order {
                if remaining_need <= TOKEN_EPSILON {
                    break;
                }
                let avail = budgets[idx].weekly_rem.min(budgets[idx].short_rem);
                if avail <= TOKEN_EPSILON {
                    continue;
                }
                let take = remaining_need.min(avail);
                budgets[idx].weekly_rem -= take;
                budgets[idx].short_rem -= take;
                remaining_need -= take;
                *day_contribs
                    .entry(budgets[idx].account_id.clone())
                    .or_insert(0.0) += take;
            }
            demand - remaining_need
        };

        let mut days: Vec<ForecastDay> = Vec::with_capacity(14);
        let mut next_refresh_at = next_midnight_ms;

        for day_offset in 0..14_i32 {
            let d_start = start_of_today_ms + day_offset as i64 * DAY_MS;
            let d_end = d_start + DAY_MS;

            let slot_bounds: Vec<(&'static str, i64, i64)> = if day_offset == 0 {
                let hours: [(&str, i64, i64); 5] = [
                    ("00:00–05:00", 0, 5),
                    ("05:00–10:00", 5, 10),
                    ("10:00–15:00", 10, 15),
                    ("15:00–20:00", 15, 20),
                    ("20:00–24:00", 20, 24),
                ];
                hours
                    .iter()
                    .map(|&(lbl, h0, h1)| (lbl, d_start + h0 * 3_600_000, d_start + h1 * 3_600_000))
                    .collect()
            } else {
                vec![("全天", d_start, d_end)]
            };

            let mut day_demand = 0.0;
            let mut day_covered = 0.0;
            let mut day_status = ForecastCoverageStatus::Covered;
            let mut day_resets: Vec<i64> = Vec::new();
            let mut day_contribs: HashMap<String, f64> = HashMap::new();
            let mut account_resets: HashMap<String, Vec<i64>> = HashMap::new();
            let mut today_slots: Vec<ForecastSlot> = Vec::new();

            for (label, slot_start, slot_end) in slot_bounds {
                let eff_start = now_ms.max(slot_start);
                if eff_start >= slot_end {
                    continue;
                }
                if day_offset == 0 && slot_end < next_refresh_at {
                    next_refresh_at = slot_end;
                }

                let mut cursor = eff_start;
                let mut slot_demand = 0.0;
                let mut slot_covered = 0.0;
                let mut slot_had_gap_when_known = false;
                let mut slot_had_gap_when_unknown = false;

                while event_cursor < events.len() && events[event_cursor].at_ms < slot_end {
                    let ev = &events[event_cursor];
                    event_cursor += 1;
                    if ev.at_ms > cursor {
                        let seg_demand =
                            daily_demand * (ev.at_ms - cursor) as f64 / DAY_MS as f64;
                        let seg_covered = allocate(&mut budgets, seg_demand, &mut day_contribs);
                        slot_demand += seg_demand;
                        slot_covered += seg_covered;
                        if seg_demand - seg_covered > TOKEN_EPSILON {
                            if later_quota_unknown {
                                slot_had_gap_when_unknown = true;
                            } else {
                                slot_had_gap_when_known = true;
                            }
                        }
                        cursor = ev.at_ms;
                    }

                    // Apply reset refill
                    if ev.is_weekly {
                        budgets[ev.account_index].weekly_rem = est_weekly_pool;
                        budgets[ev.account_index].weekly_reset_at = None;
                    } else {
                        budgets[ev.account_index].short_rem = est_short_pool;
                        budgets[ev.account_index].short_reset_at = None;
                    }
                    later_quota_unknown = true;
                    day_resets.push(ev.at_ms);
                    account_resets
                        .entry(budgets[ev.account_index].account_id.clone())
                        .or_default()
                        .push(ev.at_ms);
                }

                if slot_end > cursor {
                    let seg_demand = daily_demand * (slot_end - cursor) as f64 / DAY_MS as f64;
                    let seg_covered = allocate(&mut budgets, seg_demand, &mut day_contribs);
                    slot_demand += seg_demand;
                    slot_covered += seg_covered;
                    if seg_demand - seg_covered > TOKEN_EPSILON {
                        if later_quota_unknown {
                            slot_had_gap_when_unknown = true;
                        } else {
                            slot_had_gap_when_known = true;
                        }
                    }
                }

                let slot_status = if slot_had_gap_when_known {
                    ForecastCoverageStatus::Gap
                } else if slot_had_gap_when_unknown {
                    ForecastCoverageStatus::Unknown
                } else {
                    ForecastCoverageStatus::Covered
                };

                if day_offset == 0 {
                    today_slots.push(ForecastSlot {
                        label: label.to_string(),
                        start_ms: eff_start,
                        end_ms: slot_end,
                        demand_tokens: slot_demand,
                        covered_tokens: slot_covered,
                        status: slot_status,
                    });
                }

                day_demand += slot_demand;
                day_covered += slot_covered;
                if slot_status == ForecastCoverageStatus::Gap {
                    day_status = ForecastCoverageStatus::Gap;
                } else if slot_status == ForecastCoverageStatus::Unknown
                    && day_status != ForecastCoverageStatus::Gap
                {
                    day_status = ForecastCoverageStatus::Unknown;
                }
            }

            let mut contributions: Vec<ForecastAccountContribution> = budgets
                .iter()
                .filter_map(|b| {
                    let prov = day_contribs.get(&b.account_id).copied().unwrap_or(0.0);
                    let rsts = account_resets
                        .get(&b.account_id)
                        .cloned()
                        .unwrap_or_default();
                    if prov > TOKEN_EPSILON || !rsts.is_empty() {
                        Some(ForecastAccountContribution {
                            account_id: b.account_id.clone(),
                            email: b.email.clone(),
                            tokens_provided: prov,
                            reset_events_ms: rsts,
                        })
                    } else {
                        None
                    }
                })
                .collect();

            contributions.sort_by(|a, b| {
                b.tokens_provided
                    .partial_cmp(&a.tokens_provided)
                    .unwrap_or(Ordering::Equal)
            });

            days.push(ForecastDay {
                day_offset,
                day_start_ms: d_start,
                day_end_ms: d_end,
                status: day_status,
                demand_tokens: day_demand,
                covered_tokens: day_covered,
                reset_timestamps_ms: day_resets,
                contributions,
                today_slots,
            });
        }

        ProQuotaForecastResult {
            generated_at_ms: now_ms,
            next_refresh_at_ms: next_refresh_at,
            daily_demand_tokens: daily_demand,
            estimated_weekly_pool_tokens: est_weekly_pool,
            estimated_short_pool_tokens: est_short_pool,
            eligible_account_count: budgets.len() as i32,
            days,
            unavailable_reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        BenchmarkModelCapacity, QuotaData, QuotaSummaryGroup, QuotaSummaryWindow, TokenMix,
        TokenTotals,
    };

    #[test]
    fn forecast_14_days_today_slots_and_pro_filtering() {
        let day_start_ms: i64 = 1_800_000_000_000;
        let now_ms = day_start_ms + 7 * 3_600_000; // 07:00
        let rst_5h = DateTime::from_timestamp_millis(now_ms + 4 * 3_600_000)
            .unwrap()
            .to_rfc3339();
        let rst_wk = DateTime::from_timestamp_millis(now_ms + 5 * DAY_MS)
            .unwrap()
            .to_rfc3339();

        let mut pro = Account::new("pro@example.com");
        pro.quota = Some(QuotaData {
            quota_summary_groups: Some(vec![QuotaSummaryGroup {
                id: "gemini".to_string(),
                name: "Gemini".to_string(),
                models: vec![],
                windows: vec![
                    QuotaSummaryWindow::new("gemini:5h", "5h", 100, &rst_5h, None),
                    QuotaSummaryWindow::new("gemini:weekly", "weekly", 100, &rst_wk, None),
                ],
            }]),
            subscription_tier: Some("g1-pro-tier".to_string()),
            quota_summary_updated_at: Some((now_ms - 60_000) / 1000),
            last_updated: (now_ms - 60_000) / 1000,
            ..QuotaData::default()
        });

        // GCP ToS Pro should be excluded
        let mut gcp_pro = pro.clone();
        gcp_pro.id = "gcp-pro".to_string();
        gcp_pro.email = "gcp@example.com".to_string();
        gcp_pro.quota.as_mut().unwrap().is_gcp_tos = true;

        let cal = QuotaCalibrationResult {
            attribution_mode: "attributed".to_string(),
            cross_account_contaminated: false,
            confidence: "high".to_string(),
            weekly_drop: 50.0,
            five_hour_drop: 50.0,
            gemini_cost_usd: 20.0,
            third_party_cost_usd: 0.0,
            best_weekly_usd: Some(40.0),
            best_five_hour_usd: Some(10.0),
            mix_is_observed: true,
            token_mix: TokenMix::default(),
            benchmarks: vec![BenchmarkModelCapacity {
                model_id: "gemini-4-hydrogen".to_string(),
                display_name: "Gemini 4 Hydrogen".to_string(),
                blended_usd_per_million: 0.5,
                full_weekly_tokens: Some(80_000_000.0),
                full_five_hour_tokens: Some(20_000_000.0),
                remaining_tokens: Some(80_000_000.0),
            }],
            calibration_span_hours: 336.0,
            third_party_weekly_drop: 0.0,
            third_party_five_hour_drop: 0.0,
            best_third_party_weekly_usd: None,
            best_third_party_five_hour_usd: None,
        };

        let by_model = vec![ModelUsageBreakdown {
            model_id: "gemini-4-hydrogen".to_string(),
            exact: TokenTotals {
                input_tokens: 1_000_000,
                ..TokenTotals::default()
            },
            estimated_output_tokens: 0,
            turn_count: 10,
            estimated_cost_usd: 7.0,
            cache_savings_usd: 0.0,
        }];

        let res = QuotaForecastEngine::forecast_14_days_with_day_start(
            &[pro, gcp_pro],
            &cal,
            &by_model,
            now_ms,
            day_start_ms,
        );

        assert!(res.unavailable_reason.is_none());
        assert_eq!(res.eligible_account_count, 1);
        assert_eq!(res.days.len(), 14);
        // At 07:00, 00:00–05:00 has passed; 4 slots remain today
        assert_eq!(res.days[0].today_slots.len(), 4);
        assert_eq!(res.days[0].today_slots[0].label, "05:00–10:00");
        assert_eq!(res.days[0].status, ForecastCoverageStatus::Covered);
    }
}
