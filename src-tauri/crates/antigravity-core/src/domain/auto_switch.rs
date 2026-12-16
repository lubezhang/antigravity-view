use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::domain::quota_projection::{QuotaFamily, QuotaProjection};
use crate::models::{
    Account, AccountGroup, AutoSwitchAccountScopeMode, AutoSwitchConfig, AutoSwitchScopeMode,
    ModelGroupSettings, QuotaErrorInfo,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchDecision {
    pub should_switch: bool,
    pub trigger_reason: Option<String>,
    pub hit_group_id: Option<String>,
    pub effective_threshold: Option<i32>,
    pub current_credits: Option<f64>,
    pub candidate_account: Option<Account>,
    pub eligible_candidate_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LowModelAlert {
    pub name: String,
    pub percentage: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaAlertDecision {
    pub should_alert: bool,
    pub low_models: Vec<LowModelAlert>,
    pub recommended_account: Option<Account>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMetric {
    pub group_id: String,
    pub family: QuotaFamily,
    pub percentage: i32,
    pub five_hour: Option<i32>,
    pub weekly: Option<i32>,
    pub other: Option<i32>,
}

/// Smart Auto-Switch & Quota Alert evaluator with exact threshold hierarchy, anti-pingpong strict `>`, and sorting comparator.
pub struct AutoSwitchEngine;

impl AutoSwitchEngine {
    pub fn evaluate_now(
        current: &Account,
        all_accounts: &[Account],
        config: &AutoSwitchConfig,
        group_settings: &ModelGroupSettings,
        account_groups: &[AccountGroup],
        excluded_account_ids: &HashSet<String>,
    ) -> AutoSwitchDecision {
        Self::evaluate(
            current,
            all_accounts,
            config,
            group_settings,
            account_groups,
            excluded_account_ids,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn evaluate(
        current: &Account,
        all_accounts: &[Account],
        config: &AutoSwitchConfig,
        group_settings: &ModelGroupSettings,
        account_groups: &[AccountGroup],
        excluded_account_ids: &HashSet<String>,
        now_ms: i64,
    ) -> AutoSwitchDecision {
        if !config.enabled {
            return AutoSwitchDecision {
                should_switch: false,
                trigger_reason: None,
                hit_group_id: None,
                effective_threshold: None,
                current_credits: None,
                candidate_account: None,
                eligible_candidate_count: 0,
            };
        }

        let monitored_pool_ids =
            Self::resolve_monitored_account_ids(all_accounts, config, account_groups);
        if !monitored_pool_ids.contains(&current.id) {
            return AutoSwitchDecision {
                should_switch: false,
                trigger_reason: None,
                hit_group_id: None,
                effective_threshold: None,
                current_credits: None,
                candidate_account: None,
                eligible_candidate_count: 0,
            };
        }

        let projected_current = if current.disabled {
            current.clone()
        } else {
            Self::project_account(current, now_ms)
        };
        let monitored_groups =
            Self::resolve_monitored_groups(&projected_current, config, group_settings);

        // Check hard faults first
        let mut trigger_reason: Option<String> = None;
        let mut hit_group_id: Option<String> = None;
        let mut hit_threshold: Option<i32> = None;
        let cur_credits = projected_current
            .quota
            .as_ref()
            .and_then(|q| q.total_available_credits());

        if projected_current.disabled {
            trigger_reason = Some("current_disabled".to_string());
        } else if projected_current
            .quota
            .as_ref()
            .is_some_and(|q| q.is_forbidden)
        {
            trigger_reason = Some("current_quota_forbidden".to_string());
        } else if let Some(cur_quota) = projected_current.quota.as_ref() {
            if !cur_quota.quota_data_stale {
                let mut group_hit: Option<(String, i32)> = None;
                for gm in &monitored_groups {
                    if let Some(limit) = Self::check_group_triggered(gm, config) {
                        group_hit = Some((gm.group_id.clone(), limit));
                        break;
                    }
                }
                let credits_hit = config.credits_enabled
                    && cur_credits
                        .is_some_and(|c| c <= config.credits_threshold.max(0) as f64);

                match (group_hit, credits_hit) {
                    (Some((gid, limit)), true) => {
                        trigger_reason = Some("group_and_credits_below_threshold".to_string());
                        hit_group_id = Some(gid);
                        hit_threshold = Some(limit);
                    }
                    (Some((gid, limit)), false) => {
                        trigger_reason = Some("group_below_threshold".to_string());
                        hit_group_id = Some(gid);
                        hit_threshold = Some(limit);
                    }
                    (None, true) => {
                        trigger_reason = Some("credits_below_threshold".to_string());
                        hit_threshold = Some(config.credits_threshold.max(0));
                    }
                    (None, false) => {}
                }
            }
        }

        let Some(reason) = trigger_reason else {
            return AutoSwitchDecision {
                should_switch: false,
                trigger_reason: None,
                hit_group_id: None,
                effective_threshold: None,
                current_credits: cur_credits,
                candidate_account: None,
                eligible_candidate_count: 0,
            };
        };

        let allows_credits_only =
            config.credits_enabled && !config.claude_enabled && !config.antigravity_enabled;
        let monitored_ids: Vec<&str> = monitored_groups
            .iter()
            .map(|gm| gm.group_id.as_str())
            .collect();

        let mut candidates: Vec<(Account, f64, f64)> = Vec::new();
        for raw in all_accounts {
            if raw.id == current.id
                || !monitored_pool_ids.contains(&raw.id)
                || excluded_account_ids.contains(&raw.id)
                || raw.disabled
                || raw.pending_oauth
                || raw.is_verification_required()
                || raw.is_subscription_required()
                || raw.is_tos_violation()
            {
                continue;
            }
            if let Some(qerr) = &raw.quota_error {
                if Self::is_explicit_quota_denial(qerr) {
                    continue;
                }
            }

            let acc = Self::project_account(raw, now_ms);
            let Some(q) = acc.quota.as_ref() else {
                continue;
            };
            if q.is_forbidden || q.quota_data_stale {
                continue;
            }
            if q.models.is_empty() && !allows_credits_only {
                continue;
            }

            let acc_metrics = Self::resolve_monitored_groups(&acc, config, group_settings);
            if !allows_credits_only {
                if monitored_ids.is_empty() {
                    continue;
                }
                let by_id: HashMap<&str, &GroupMetric> = acc_metrics
                    .iter()
                    .map(|m| (m.group_id.as_str(), m))
                    .collect();
                let mut all_ready = true;
                for &req_id in &monitored_ids {
                    let Some(m) = by_id.get(req_id) else {
                        all_ready = false;
                        break;
                    };
                    if !Self::is_group_switch_ready(m, config) {
                        all_ready = false;
                        break;
                    }
                }
                if !all_ready {
                    continue;
                }
            }

            let acc_credits = q.total_available_credits();
            if config.credits_enabled {
                let Some(c) = acc_credits else {
                    continue;
                };
                if c <= config.credits_threshold.max(0) as f64 {
                    continue;
                }
            }

            let has_family_customization = !config.claude_enabled
                || !config.antigravity_enabled
                || config.claude_threshold.is_some()
                || config.antigravity_threshold.is_some();

            let rank_pct = if !has_family_customization && !q.models.is_empty() {
                let sum: i64 = q.models.iter().map(|m| m.percentage as i64).sum();
                sum as f64 / q.models.len() as f64
            } else if !acc_metrics.is_empty() {
                let sum: i64 = acc_metrics.iter().map(|m| m.percentage as i64).sum();
                sum as f64 / acc_metrics.len() as f64
            } else {
                0.0
            };

            candidates.push((acc, rank_pct, acc_credits.unwrap_or(-1.0)));
        }

        candidates.sort_by(|lhs, rhs| {
            if (lhs.1 - rhs.1).abs() > 0.0001 {
                return rhs.1.partial_cmp(&lhs.1).unwrap_or(Ordering::Equal);
            }
            if (lhs.2 - rhs.2).abs() > 0.0001 {
                return rhs.2.partial_cmp(&lhs.2).unwrap_or(Ordering::Equal);
            }
            lhs.0.last_used.cmp(&rhs.0.last_used)
        });

        let eligible_count = candidates.len();
        let best = candidates.into_iter().next().map(|(acc, _, _)| acc);

        AutoSwitchDecision {
            should_switch: true,
            trigger_reason: Some(reason),
            hit_group_id,
            effective_threshold: hit_threshold,
            current_credits: cur_credits,
            candidate_account: best,
            eligible_candidate_count: eligible_count,
        }
    }

    pub fn evaluate_quota_alert_now(
        current: &Account,
        all_accounts: &[Account],
        threshold: i32,
    ) -> QuotaAlertDecision {
        Self::evaluate_quota_alert(
            current,
            all_accounts,
            threshold,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn evaluate_quota_alert(
        current: &Account,
        all_accounts: &[Account],
        threshold: i32,
        now_ms: i64,
    ) -> QuotaAlertDecision {
        if current.disabled {
            return QuotaAlertDecision {
                should_alert: false,
                low_models: Vec::new(),
                recommended_account: None,
            };
        }
        let Some(raw_quota) = current.quota.as_ref() else {
            return QuotaAlertDecision {
                should_alert: false,
                low_models: Vec::new(),
                recommended_account: None,
            };
        };

        let q = QuotaProjection::effective_at(raw_quota, now_ms);
        let low_models: Vec<LowModelAlert> = if q.is_forbidden {
            vec![LowModelAlert {
                name: "all".to_string(),
                percentage: 0,
            }]
        } else {
            q.models
                .iter()
                .filter(|m| m.percentage <= threshold)
                .map(|m| LowModelAlert {
                    name: m.display_name.clone().unwrap_or_else(|| m.name.clone()),
                    percentage: m.percentage,
                })
                .collect()
        };

        if low_models.is_empty() {
            return QuotaAlertDecision {
                should_alert: false,
                low_models: Vec::new(),
                recommended_account: None,
            };
        }

        let recommendation =
            Self::pick_recommended_account(Some(&current.id), all_accounts, now_ms);
        QuotaAlertDecision {
            should_alert: true,
            low_models,
            recommended_account: recommendation,
        }
    }

    pub fn pick_recommended_account_now(
        excluding_current_id: Option<&str>,
        all_accounts: &[Account],
    ) -> Option<Account> {
        Self::pick_recommended_account(
            excluding_current_id,
            all_accounts,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn pick_recommended_account(
        excluding_current_id: Option<&str>,
        all_accounts: &[Account],
        now_ms: i64,
    ) -> Option<Account> {
        let mut ranked: Vec<(Account, f64)> = all_accounts
            .iter()
            .filter(|acc| {
                excluding_current_id != Some(acc.id.as_str()) && !acc.disabled && !acc.pending_oauth
            })
            .filter_map(|raw| {
                let acc = Self::project_account(raw, now_ms);
                let q = acc.quota.as_ref()?;
                if q.is_forbidden || q.models.is_empty() {
                    return None;
                }
                let sum: i64 = q.models.iter().map(|m| m.percentage as i64).sum();
                let avg = sum as f64 / q.models.len() as f64;
                Some((acc, avg))
            })
            .collect();

        ranked.sort_by(|lhs, rhs| {
            if (lhs.1 - rhs.1).abs() > 0.0001 {
                return rhs.1.partial_cmp(&lhs.1).unwrap_or(Ordering::Equal);
            }
            lhs.0.last_used.cmp(&rhs.0.last_used)
        });

        ranked.into_iter().next().map(|(acc, _)| acc)
    }

    pub fn is_explicit_quota_denial(error: &QuotaErrorInfo) -> bool {
        let reason = error.reason.as_deref().unwrap_or("").to_uppercase();
        if matches!(
            reason.as_str(),
            "VALIDATION_REQUIRED" | "SUBSCRIPTION_REQUIRED" | "TOS_VIOLATION"
        ) {
            return true;
        }
        if error.validation_url.as_deref().is_some_and(|v| !v.is_empty()) {
            return true;
        }
        false
    }

    pub fn resolve_monitored_groups(
        account: &Account,
        config: &AutoSwitchConfig,
        group_settings: &ModelGroupSettings,
    ) -> Vec<GroupMetric> {
        let Some(quota) = account.quota.as_ref() else {
            return Vec::new();
        };
        let mut metrics: Vec<GroupMetric> = Vec::new();

        if config.scope_mode == AutoSwitchScopeMode::AnyGroup && !quota.quota_summary_stale {
            if let Some(summary_groups) = quota.quota_summary_groups.as_ref() {
                if !summary_groups.is_empty() {
                    for sg in summary_groups {
                        if ModelGroupSettings::is_retired_model(&sg.id) {
                            continue;
                        }
                        let family = QuotaFamily::from_identifier(&sg.id);
                        if !Self::is_family_enabled(family, config) {
                            continue;
                        }
                        let h5_min = sg
                            .windows
                            .iter()
                            .filter(|w| w.period.eq_ignore_ascii_case("5h"))
                            .map(|w| w.percentage)
                            .min();
                        let wk_min = sg
                            .windows
                            .iter()
                            .filter(|w| w.period.to_lowercase().contains("week"))
                            .map(|w| w.percentage)
                            .min();
                        let other_min = sg
                            .windows
                            .iter()
                            .filter(|w| {
                                let p = w.period.to_lowercase();
                                p != "5h" && !p.contains("week")
                            })
                            .map(|w| w.percentage)
                            .min();
                        let Some(min_all) = sg.windows.iter().map(|w| w.percentage).min() else {
                            continue;
                        };
                        metrics.push(GroupMetric {
                            group_id: sg.id.clone(),
                            family,
                            percentage: min_all,
                            five_hour: h5_min,
                            weekly: wk_min,
                            other: other_min,
                        });
                    }
                    return metrics;
                }
            }
        }

        // Legacy / selected_groups aggregation via group_settings
        let target_ids: &[String] = if config.scope_mode == AutoSwitchScopeMode::SelectedGroups
            && !config.selected_group_ids.is_empty()
        {
            &config.selected_group_ids
        } else {
            &group_settings.group_order
        };

        for gid in target_ids {
            let fam = match gid.as_str() {
                "g4_carbon" => QuotaFamily::Carbon,
                "claude_45" => QuotaFamily::Claude,
                "g3_pro" | "g3_flash" => QuotaFamily::Gemini,
                _ => QuotaFamily::from_identifier(gid),
            };
            if !Self::is_family_enabled(fam, config) {
                continue;
            }
            let matched: Vec<i32> = quota
                .models
                .iter()
                .filter(|m| group_settings.resolve_group_id(&m.name) == *gid)
                .map(|m| m.percentage)
                .collect();
            if matched.is_empty() {
                continue;
            }
            let sum: i64 = matched.iter().map(|&p| p as i64).sum();
            let avg = (sum as f64 / matched.len() as f64).round() as i32;
            metrics.push(GroupMetric {
                group_id: gid.clone(),
                family: fam,
                percentage: avg,
                five_hour: None,
                weekly: None,
                other: None,
            });
        }

        metrics
    }

    // --- Internal helpers ---

    fn project_account(acc: &Account, now_ms: i64) -> Account {
        let mut copy = acc.clone();
        if let Some(q) = &acc.quota {
            copy.quota = Some(QuotaProjection::effective_at(q, now_ms));
        }
        copy
    }

    fn resolve_monitored_account_ids(
        all_accounts: &[Account],
        config: &AutoSwitchConfig,
        account_groups: &[AccountGroup],
    ) -> HashSet<String> {
        if config.account_scope_mode == AutoSwitchAccountScopeMode::AllAccounts {
            return all_accounts.iter().map(|a| a.id.clone()).collect();
        }
        let mut allowed: HashSet<String> = config.selected_account_ids.iter().cloned().collect();
        if !config.selected_tags.is_empty() {
            let tag_set: HashSet<String> = config
                .selected_tags
                .iter()
                .map(|t| t.to_lowercase())
                .collect();
            for acc in all_accounts {
                if acc
                    .tags
                    .iter()
                    .any(|t| tag_set.contains(&t.to_lowercase()))
                {
                    allowed.insert(acc.id.clone());
                }
            }
        }
        if !config.selected_account_group_ids.is_empty() {
            let gid_set: HashSet<&str> = config
                .selected_account_group_ids
                .iter()
                .map(String::as_str)
                .collect();
            for grp in account_groups {
                if gid_set.contains(grp.id.as_str()) {
                    for aid in &grp.account_ids {
                        allowed.insert(aid.clone());
                    }
                }
            }
        }
        allowed
    }

    fn is_family_enabled(family: QuotaFamily, config: &AutoSwitchConfig) -> bool {
        match family {
            QuotaFamily::Claude => config.claude_enabled,
            QuotaFamily::Gemini | QuotaFamily::Carbon => config.antigravity_enabled,
            QuotaFamily::Other => true,
        }
    }

    fn family_override_threshold(family: QuotaFamily, config: &AutoSwitchConfig) -> Option<i32> {
        match family {
            QuotaFamily::Claude => config.claude_threshold.map(|v| v.clamp(0, 100)),
            QuotaFamily::Gemini | QuotaFamily::Carbon => {
                config.antigravity_threshold.map(|v| v.clamp(0, 100))
            }
            QuotaFamily::Other => None,
        }
    }

    /// Strict priority: family override > 5h/weekly window thresholds > global threshold.
    fn check_group_triggered(group: &GroupMetric, config: &AutoSwitchConfig) -> Option<i32> {
        let global_limit = config.threshold.clamp(0, 100);
        if let Some(fam_limit) = Self::family_override_threshold(group.family, config) {
            return (group.percentage <= fam_limit).then_some(fam_limit);
        }
        if config.window_thresholds_enabled {
            let h5_limit = config.five_hour_threshold.clamp(0, 100);
            let wk_limit = config.weekly_threshold.clamp(0, 100);
            if let Some(h5) = group.five_hour {
                if h5 <= h5_limit {
                    return Some(h5_limit);
                }
            }
            if let Some(wk) = group.weekly {
                if wk <= wk_limit {
                    return Some(wk_limit);
                }
            }
            if let Some(ot) = group.other {
                if ot <= global_limit {
                    return Some(global_limit);
                }
            }
            if group.five_hour.is_none()
                && group.weekly.is_none()
                && group.percentage <= global_limit
            {
                return Some(global_limit);
            }
            return None;
        }
        (group.percentage <= global_limit).then_some(global_limit)
    }

    /// Anti-pingpong strict `>`: candidate must be > 0 AND strictly greater than effective threshold.
    fn is_group_switch_ready(group: &GroupMetric, config: &AutoSwitchConfig) -> bool {
        let global_limit = config.threshold.clamp(0, 100);
        if let Some(fam_limit) = Self::family_override_threshold(group.family, config) {
            return group.percentage > 0 && group.percentage > fam_limit;
        }
        if config.window_thresholds_enabled {
            let h5_limit = config.five_hour_threshold.clamp(0, 100);
            let wk_limit = config.weekly_threshold.clamp(0, 100);
            let mut checked = false;
            if let Some(h5) = group.five_hour {
                checked = true;
                if !(h5 > 0 && h5 > h5_limit) {
                    return false;
                }
            }
            if let Some(wk) = group.weekly {
                checked = true;
                if !(wk > 0 && wk > wk_limit) {
                    return false;
                }
            }
            if let Some(ot) = group.other {
                checked = true;
                if !(ot > 0 && ot > global_limit) {
                    return false;
                }
            }
            return if checked {
                true
            } else {
                group.percentage > 0 && group.percentage > global_limit
            };
        }
        group.percentage > 0 && group.percentage > global_limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelQuota, QuotaData, QuotaSummaryGroup, QuotaSummaryWindow};
    use chrono::DateTime;

    fn make_acc(email: &str, gemini_5h: i32, claude_5h: i32, last_used: i64, future_iso: &str) -> Account {
        let mut acc = Account::new(email);
        acc.last_used = last_used;
        acc.quota = Some(QuotaData {
            models: vec![
                ModelQuota::new("gemini-3.1-pro-high", None, gemini_5h, future_iso, None),
                ModelQuota::new("claude-sonnet-4-6", None, claude_5h, future_iso, None),
            ],
            quota_summary_groups: Some(vec![
                QuotaSummaryGroup {
                    id: "gemini".to_string(),
                    name: "Gemini".to_string(),
                    models: vec![],
                    windows: vec![QuotaSummaryWindow::new(
                        "gemini:5h",
                        "5h",
                        gemini_5h,
                        future_iso,
                        None,
                    )],
                },
                QuotaSummaryGroup {
                    id: "claude".to_string(),
                    name: "Claude".to_string(),
                    models: vec![],
                    windows: vec![QuotaSummaryWindow::new(
                        "claude:5h",
                        "5h",
                        claude_5h,
                        future_iso,
                        None,
                    )],
                },
            ]),
            ..QuotaData::default()
        });
        acc
    }

    #[test]
    fn threshold_hierarchy_and_anti_pingpong() {
        let now_ms: i64 = 1_800_000_000_000;
        let future_iso = DateTime::from_timestamp_millis(now_ms + 3_600_000)
            .unwrap()
            .to_rfc3339();

        let current = make_acc("cur@example.com", 5, 80, 100, &future_iso);
        // == family threshold 10 -> rejected by strict `>`
        let boundary = make_acc("boundary@example.com", 10, 90, 50, &future_iso);
        let good = make_acc("good@example.com", 60, 70, 80, &future_iso);

        let cfg = AutoSwitchConfig {
            enabled: true,
            threshold: 5,
            antigravity_threshold: Some(10),
            ..AutoSwitchConfig::default()
        };

        let decision = AutoSwitchEngine::evaluate(
            &current,
            &[current.clone(), boundary, good],
            &cfg,
            &ModelGroupSettings::default_settings(),
            &[],
            &HashSet::new(),
            now_ms,
        );

        assert!(decision.should_switch);
        assert_eq!(
            decision.trigger_reason.as_deref(),
            Some("group_below_threshold")
        );
        assert_eq!(decision.hit_group_id.as_deref(), Some("gemini"));
        assert_eq!(decision.effective_threshold, Some(10));
        assert_eq!(
            decision.candidate_account.as_ref().map(|a| a.email.as_str()),
            Some("good@example.com")
        );
        assert_eq!(decision.eligible_candidate_count, 1);
    }

    #[test]
    fn quota_alert_and_explicit_denial() {
        let now_ms: i64 = 1_800_000_000_000;
        let future_iso = DateTime::from_timestamp_millis(now_ms + 3_600_000)
            .unwrap()
            .to_rfc3339();
        let current = make_acc("cur@example.com", 15, 80, 100, &future_iso);
        let better = make_acc("better@example.com", 90, 95, 50, &future_iso);

        let alert = AutoSwitchEngine::evaluate_quota_alert(
            &current,
            &[current.clone(), better],
            20,
            now_ms,
        );
        assert!(alert.should_alert);
        assert_eq!(alert.low_models.len(), 1);
        assert_eq!(alert.low_models[0].name, "gemini-3.1-pro-high");
        assert_eq!(
            alert.recommended_account.as_ref().map(|a| a.email.as_str()),
            Some("better@example.com")
        );

        let mut err = QuotaErrorInfo::new("denied");
        err.reason = Some("TOS_VIOLATION".to_string());
        assert!(AutoSwitchEngine::is_explicit_quota_denial(&err));
    }
}
