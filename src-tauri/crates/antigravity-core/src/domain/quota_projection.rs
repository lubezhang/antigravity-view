use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::models::{ModelGroupSettings, QuotaData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuotaFamily {
    Claude,
    Gemini,
    Carbon,
    Other,
}

impl QuotaFamily {
    pub const ALL: &'static [Self] = &[Self::Claude, Self::Gemini, Self::Carbon, Self::Other];

    pub fn from_identifier(identifier: &str) -> Self {
        let lower = identifier.trim().to_lowercase();
        if lower.contains("argon") {
            return Self::Other;
        }
        if lower.contains("carbon") {
            return Self::Carbon;
        }
        if lower.starts_with("3p") || lower.contains("claude") || lower.contains("gpt-oss") {
            return Self::Claude;
        }
        if lower.contains("gemini")
            || lower.contains("hydrogen")
            || lower.contains("neon")
            || lower.contains("orchestrator")
        {
            return Self::Gemini;
        }
        Self::Other
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FamilyWeeklyState {
    active_exhausted: bool,
    expired_and_restored: bool,
}

/// Non-destructive local quota projection (`effective_now` / `effective_at`) implementing reset recovery & weekly gating.
pub struct QuotaProjection;

impl QuotaProjection {
    pub fn effective_now(quota: &QuotaData) -> QuotaData {
        Self::effective_at(quota, Utc::now().timestamp_millis())
    }

    pub fn effective_at(quota: &QuotaData, now_ms: i64) -> QuotaData {
        if quota.is_forbidden || quota.quota_data_stale {
            return quota.clone();
        }

        // Phase 1: gather weekly window state per family
        let mut weekly_by_family: HashMap<QuotaFamily, FamilyWeeklyState> = HashMap::new();

        let observe_weekly = |weekly_by_family: &mut HashMap<QuotaFamily, FamilyWeeklyState>,
                              family: QuotaFamily,
                              percentage: i32,
                              reset_time: &str,
                              summary_exhausted: Option<bool>| {
            if family == QuotaFamily::Other {
                return;
            }
            let st = weekly_by_family.entry(family).or_default();
            if let Some(reset_ms) = Self::parse_rfc3339_ms(reset_time) {
                if reset_ms <= now_ms {
                    st.expired_and_restored = true;
                    return;
                }
            }
            if percentage <= 0 || summary_exhausted == Some(true) {
                st.active_exhausted = true;
            }
        };

        if let Some(groups) = &quota.quota_summary_groups {
            for group in groups {
                if ModelGroupSettings::is_retired_model(&group.id) {
                    continue;
                }
                for w in &group.windows {
                    if !ModelGroupSettings::is_retired_model(&w.id)
                        && Self::is_weekly_period(&w.period, &w.id)
                    {
                        observe_weekly(
                            &mut weekly_by_family,
                            QuotaFamily::from_identifier(&w.id),
                            w.percentage,
                            &w.reset_time,
                            w.summary_exhausted,
                        );
                    }
                }
            }
        }
        for model in &quota.models {
            if !ModelGroupSettings::is_retired_model(&model.name)
                && Self::is_summary_weekly_model(&model.name)
            {
                observe_weekly(
                    &mut weekly_by_family,
                    QuotaFamily::from_identifier(&model.name),
                    model.percentage,
                    &model.reset_time,
                    model.summary_exhausted,
                );
            }
        }

        // Phase 2: project summary groups & models
        let project_bucket = |family: QuotaFamily,
                              is_weekly: bool,
                              percentage: i32,
                              reset_time: &str,
                              summary_exhausted: Option<bool>|
         -> (i32, Option<bool>) {
            let reset_ms = Self::parse_rfc3339_ms(reset_time);
            let is_expired = reset_ms.is_some_and(|ms| ms <= now_ms);
            let weekly_state = weekly_by_family.get(&family).copied().unwrap_or_default();

            if is_weekly {
                if is_expired {
                    (100, Some(false))
                } else {
                    (percentage, summary_exhausted)
                }
            } else if weekly_state.active_exhausted {
                if is_expired {
                    (0, Some(true))
                } else {
                    (percentage, summary_exhausted)
                }
            } else {
                let was_exhausted_without_reset = weekly_state.expired_and_restored
                    && reset_ms.is_none()
                    && (percentage <= 0 || summary_exhausted == Some(true));
                if is_expired || was_exhausted_without_reset {
                    (100, Some(false))
                } else {
                    (percentage, summary_exhausted)
                }
            }
        };

        let mut copy = quota.clone();
        if let Some(groups) = &quota.quota_summary_groups {
            copy.quota_summary_groups = Some(
                groups
                    .iter()
                    .filter(|g| !ModelGroupSettings::is_retired_model(&g.id))
                    .map(|group| {
                        let mut g = group.clone();
                        g.windows = group
                            .windows
                            .iter()
                            .filter(|w| !ModelGroupSettings::is_retired_model(&w.id))
                            .map(|w| {
                                let fam = QuotaFamily::from_identifier(&w.id);
                                let is_weekly = Self::is_weekly_period(&w.period, &w.id);
                                let (pct, exh) = project_bucket(
                                    fam,
                                    is_weekly,
                                    w.percentage,
                                    &w.reset_time,
                                    w.summary_exhausted,
                                );
                                let mut nw = w.clone();
                                nw.percentage = pct;
                                nw.summary_exhausted = exh;
                                nw
                            })
                            .collect();
                        g
                    })
                    .collect(),
            );
        }

        copy.models = quota
            .models
            .iter()
            .filter(|m| !ModelGroupSettings::is_retired_model(&m.name))
            .map(|m| {
                let fam = QuotaFamily::from_identifier(&m.name);
                let is_weekly = Self::is_summary_weekly_model(&m.name);
                let (pct, exh) = project_bucket(
                    fam,
                    is_weekly,
                    m.percentage,
                    &m.reset_time,
                    m.summary_exhausted,
                );
                let mut nm = m.clone();
                nm.percentage = pct;
                nm.summary_exhausted = exh;
                nm
            })
            .collect();

        copy
    }

    pub fn is_weekly_blocked(family: QuotaFamily, quota: &QuotaData, now_ms: i64) -> bool {
        if let Some(groups) = &quota.quota_summary_groups {
            for g in groups {
                for w in &g.windows {
                    if QuotaFamily::from_identifier(&w.id) == family
                        && Self::is_weekly_period(&w.period, &w.id)
                    {
                        if let Some(rms) = Self::parse_rfc3339_ms(&w.reset_time) {
                            if rms <= now_ms {
                                continue;
                            }
                        }
                        if w.percentage <= 0 || w.summary_exhausted == Some(true) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn is_weekly_blocked_now(family: QuotaFamily, quota: &QuotaData) -> bool {
        Self::is_weekly_blocked(family, quota, Utc::now().timestamp_millis())
    }

    pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.timestamp_millis())
    }

    fn is_weekly_period(period: &str, id: &str) -> bool {
        let p = period.to_lowercase();
        let i = id.to_lowercase();
        p.contains("week") || p == "7d" || i.contains("weekly")
    }

    fn is_summary_weekly_model(name: &str) -> bool {
        let l = name.to_lowercase();
        l.contains(":weekly") || l.ends_with("-weekly")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelQuota, QuotaSummaryGroup, QuotaSummaryWindow};

    fn iso_ms(ms: i64) -> String {
        DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339()
    }

    #[test]
    fn weekly_gating_suppresses_expired_5h_and_restores_on_weekly_expiry() {
        let now_ms: i64 = 1_800_000_000_000;
        let past_iso = iso_ms(now_ms - 60_000);
        let future_iso = iso_ms(now_ms + 3_600_000);

        let quota = QuotaData {
            models: vec![
                ModelQuota::new("gemini-2.5-pro", None, 10, &past_iso, None),
                ModelQuota::new("gemini-4-neon", None, 0, &past_iso, Some(true)),
            ],
            quota_summary_groups: Some(vec![
                QuotaSummaryGroup {
                    id: "gemini".to_string(),
                    name: "Gemini".to_string(),
                    models: vec![],
                    windows: vec![
                        QuotaSummaryWindow::new("gemini:5h", "5h", 0, &past_iso, Some(true)),
                        QuotaSummaryWindow::new("gemini:weekly", "weekly", 0, &future_iso, Some(true)),
                    ],
                },
                QuotaSummaryGroup {
                    id: "argon:weekly".to_string(),
                    name: "Argon".to_string(),
                    models: vec![],
                    windows: vec![],
                },
            ]),
            ..QuotaData::default()
        };

        let projected = QuotaProjection::effective_at(&quota, now_ms);
        assert_eq!(projected.quota_summary_groups.as_ref().unwrap().len(), 1);
        assert_eq!(projected.models.len(), 1);
        assert_eq!(projected.models[0].percentage, 0);
        assert_eq!(projected.models[0].summary_exhausted, Some(true));
        let h5 = &projected.quota_summary_groups.as_ref().unwrap()[0].windows[0];
        assert_eq!(h5.percentage, 0);
        assert_eq!(h5.summary_exhausted, Some(true));
        assert!(QuotaProjection::is_weekly_blocked(QuotaFamily::Gemini, &quota, now_ms));

        // When weekly expires too, both restore to 100%
        let quota2 = QuotaData {
            models: vec![ModelQuota::new("gemini-4-neon", None, 0, "", Some(true))],
            quota_summary_groups: Some(vec![QuotaSummaryGroup {
                id: "gemini".to_string(),
                name: "Gemini".to_string(),
                models: vec![],
                windows: vec![
                    QuotaSummaryWindow::new("gemini:5h", "5h", 0, &past_iso, Some(true)),
                    QuotaSummaryWindow::new("gemini:weekly", "weekly", 0, &past_iso, Some(true)),
                ],
            }]),
            ..QuotaData::default()
        };
        let projected2 = QuotaProjection::effective_at(&quota2, now_ms);
        assert!(projected2.quota_summary_groups.as_ref().unwrap()[0]
            .windows
            .iter()
            .all(|w| w.percentage == 100 && w.summary_exhausted == Some(false)));
        // Missing resetTime model restored when weekly expired
        assert_eq!(projected2.models[0].percentage, 100);
        assert_eq!(projected2.models[0].summary_exhausted, Some(false));
        assert!(!QuotaProjection::is_weekly_blocked(QuotaFamily::Gemini, &quota2, now_ms));
    }
}
