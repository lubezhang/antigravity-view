use std::cmp::Ordering;
use std::collections::HashMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::domain::quota_forecast::local_start_of_day_ms;
use crate::domain::quota_projection::QuotaProjection;
use crate::domain::tier_normalizer::{NormalizedTier, TierClass, TierNormalizer};
use crate::domain::token_pricing::TokenPricing;
use crate::models::{
    Account, ModelGroupSettings, QuotaCalibrationResult, QuotaData, QuotaSummaryWindow,
    TokenCallRecord,
};

// MARK: - Runway Burn Rate Window & Quota Pool

/// 实时 Token 消耗速率采样窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum RunwayBurnRateWindow {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "15m")]
    Last15Minutes,
    #[serde(rename = "1h")]
    Last1Hour,
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "24h")]
    Last24Hours,
    #[serde(rename = "7d")]
    Last7Days,
}

impl RunwayBurnRateWindow {
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Last15Minutes,
        Self::Last1Hour,
        Self::Today,
        Self::Last24Hours,
        Self::Last7Days,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Last15Minutes => "15m",
            Self::Last1Hour => "1h",
            Self::Today => "today",
            Self::Last24Hours => "24h",
            Self::Last7Days => "7d",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "智能实时",
            Self::Last15Minutes => "近 15 分钟",
            Self::Last1Hour => "近 1 小时",
            Self::Today => "今天",
            Self::Last24Hours => "近 24 小时",
            Self::Last7Days => "近 7 天",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Auto => "实时",
            Self::Last15Minutes => "15m",
            Self::Last1Hour => "1h",
            Self::Today => "今天",
            Self::Last24Hours => "24h",
            Self::Last7Days => "7d",
        }
    }
}

/// 独立计费配额池（Antigravity 中 Gemini 共享池与 Claude / 3P 池分别独立计数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunwayQuotaPool {
    Gemini,
    Claude,
}

impl RunwayQuotaPool {
    pub const ALL: &'static [Self] = &[Self::Gemini, Self::Claude];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Gemini => "Gemini 共享池",
            Self::Claude => "Claude / 3P 池",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Gemini => "Gemini",
            Self::Claude => "Claude/3P",
        }
    }
}

// MARK: - Burn Rate & Capacity Models

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunwayBurnRateSnapshot {
    pub window: RunwayBurnRateWindow,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub effective_hours: f64,
    pub call_count: i64,
    pub total_tokens: u64,
    pub non_cache_tokens: u64,
    pub total_cost_usd: f64,
    pub tokens_per_hour: f64,
    pub non_cache_tokens_per_hour: f64,
    pub usd_per_hour: f64,
    pub calls_per_hour: f64,
    #[serde(default)]
    pub gemini_usd_per_hour: f64,
    #[serde(default)]
    pub claude_usd_per_hour: f64,
}

impl RunwayBurnRateSnapshot {
    pub fn has_usage(&self) -> bool {
        self.call_count > 0 && (self.total_cost_usd > 0.0 || self.total_tokens > 0)
    }

    pub fn dominant_pool(&self) -> RunwayQuotaPool {
        if self.claude_usd_per_hour > self.gemini_usd_per_hour {
            RunwayQuotaPool::Claude
        } else {
            RunwayQuotaPool::Gemini
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunwayCapacitySource {
    /// 来自本机历史配额降幅与同窗口 Token 消费的实测校准。
    Calibrated,
    /// 无足够配额降幅历史时的行业经验基准（Pro 5h ≈ $12 / 周 ≈ $48）。
    PriorEstimate,
}

impl RunwayCapacitySource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Calibrated => "历史配额实测校准",
            Self::PriorEstimate => "基准经验估算",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunwayBottleneck {
    None,
    FiveHourRateLimited,
    WeeklyExhausted,
    Mixed,
}

impl RunwayBottleneck {
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "配额充足",
            Self::FiveHourRateLimited => "5 小时窗口打满（冷却中）",
            Self::WeeklyExhausted => "周限额耗尽",
            Self::Mixed => "5h 与周限额同时触顶",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunwayHealthLevel {
    Sustainable,
    Healthy,
    Warning,
    Critical,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaidAccountRunwayContribution {
    pub account_id: String,
    pub email: String,
    pub tier_label: String,
    pub tier_class: TierClass,
    pub capacity_multiplier: f64,
    pub short_fraction: f64,
    pub weekly_fraction: f64,
    pub has_weekly_window: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_reset_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_reset_at_ms: Option<i64>,
    pub short_capacity_usd: f64,
    pub weekly_capacity_usd: f64,
    pub immediate_available_usd: f64,
    pub pending_local_deduction_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_runway_hours: Option<f64>,
    pub is_exhausted_now: bool,
    pub is_weekly_blocked_now: bool,
}

impl PaidAccountRunwayContribution {
    pub fn short_percent(&self) -> i32 {
        (self.short_fraction * 100.0).round() as i32
    }

    pub fn weekly_percent(&self) -> i32 {
        (self.weekly_fraction * 100.0).round() as i32
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaidAccountTierSummary {
    pub label: String,
    pub count: i32,
    pub multiplier: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaidAccountRunwayEstimate {
    pub generated_at_ms: i64,
    pub requested_window: RunwayBurnRateWindow,
    pub active_burn_rate: RunwayBurnRateSnapshot,
    pub instant_15m_burn_rate: RunwayBurnRateSnapshot,
    pub binding_pool: RunwayQuotaPool,
    pub binding_pool_usd_per_hour: f64,
    pub capacity_source: RunwayCapacitySource,
    pub pro_five_hour_capacity_usd: f64,
    pub pro_weekly_capacity_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_span_hours: Option<f64>,
    pub calibration_weekly_drop: f64,
    pub calibration_five_hour_drop: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_confidence: Option<String>,
    pub pending_local_deduction_usd: f64,

    // Account Pool Counts
    pub total_managed_accounts: i32,
    pub eligible_paid_count: i32,
    pub ignored_free_count: i32,
    pub ignored_unknown_count: i32,
    pub unavailable_paid_count: i32,
    pub tier_breakdown: Vec<PaidAccountTierSummary>,

    // Pool Capacity & Current Stock
    pub total_immediate_available_usd: f64,
    pub total_short_pool_capacity_usd: f64,
    pub total_weekly_pool_capacity_usd: f64,
    /// 付费池理论周再生速率（USD/h），等于 sum(weeklyCapacity / 168h)。
    pub weekly_regen_usd_per_hour: f64,
    /// 当前实时消耗速率 ÷ 付费池周再生速率（< 1.0 表示长期可持续）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady_state_load_ratio: Option<f64>,

    // Runway Projections
    /// 不计未来配额重置的当前存量续航（小时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_runway_hours: Option<f64>,
    /// 计入 5h / 周配额自动重置与多账号轮切后的预计连续可用时长（小时）；当 `is_sustainable == true` 时代表已超过最大推演地平线（30 天）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuous_runway_hours: Option<f64>,
    /// 是否在 30 天推演期内可持续覆盖不断供。
    pub is_sustainable: bool,
    /// 推演地平线时长（小时，默认 720h = 30 天）。
    pub horizon_hours: f64,
    /// 预计首次断供时间戳（UTC ms，若可持续或无数据则为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_exhausted_at_ms: Option<i64>,
    /// 断供后最近一次可恢复额度的重置时间戳（UTC ms）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_recovery_at_ms: Option<i64>,
    pub bottleneck: RunwayBottleneck,
    pub health_level: RunwayHealthLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,

    pub account_contributions: Vec<PaidAccountRunwayContribution>,
}

impl PaidAccountRunwayEstimate {
    pub fn active_now_paid_count(&self) -> usize {
        self.account_contributions
            .iter()
            .filter(|c| !c.is_exhausted_now)
            .count()
    }

    pub fn empty(now_ms: i64) -> Self {
        let zero_rate = RunwayBurnRateSnapshot {
            window: RunwayBurnRateWindow::Last1Hour,
            window_start_ms: now_ms - 3_600_000,
            window_end_ms: now_ms,
            effective_hours: 1.0,
            call_count: 0,
            total_tokens: 0,
            non_cache_tokens: 0,
            total_cost_usd: 0.0,
            tokens_per_hour: 0.0,
            non_cache_tokens_per_hour: 0.0,
            usd_per_hour: 0.0,
            calls_per_hour: 0.0,
            gemini_usd_per_hour: 0.0,
            claude_usd_per_hour: 0.0,
        };
        Self {
            generated_at_ms: now_ms,
            requested_window: RunwayBurnRateWindow::Auto,
            active_burn_rate: zero_rate.clone(),
            instant_15m_burn_rate: zero_rate,
            binding_pool: RunwayQuotaPool::Gemini,
            binding_pool_usd_per_hour: 0.0,
            capacity_source: RunwayCapacitySource::PriorEstimate,
            pro_five_hour_capacity_usd: PaidAccountRunwayEngine::DEFAULT_PRO_FIVE_HOUR_USD,
            pro_weekly_capacity_usd: PaidAccountRunwayEngine::DEFAULT_PRO_WEEKLY_USD,
            calibration_span_hours: None,
            calibration_weekly_drop: 0.0,
            calibration_five_hour_drop: 0.0,
            calibration_confidence: None,
            pending_local_deduction_usd: 0.0,
            total_managed_accounts: 0,
            eligible_paid_count: 0,
            ignored_free_count: 0,
            ignored_unknown_count: 0,
            unavailable_paid_count: 0,
            tier_breakdown: Vec::new(),
            total_immediate_available_usd: 0.0,
            total_short_pool_capacity_usd: 0.0,
            total_weekly_pool_capacity_usd: 0.0,
            weekly_regen_usd_per_hour: 0.0,
            steady_state_load_ratio: None,
            stock_runway_hours: None,
            continuous_runway_hours: None,
            is_sustainable: false,
            horizon_hours: 720.0,
            estimated_exhausted_at_ms: None,
            next_recovery_at_ms: None,
            bottleneck: RunwayBottleneck::None,
            health_level: RunwayHealthLevel::Unavailable,
            unavailable_reason: Some("正在初始化账号与 Token 用量数据…".to_string()),
            account_contributions: Vec::new(),
        }
    }
}

// MARK: - Paid Account Runway Engine

const USD_EPSILON: f64 = 1e-6;
const HOUR_MS: i64 = 3_600_000;
const FIVE_HOURS_MS: i64 = 5 * 3_600_000;
const SEVEN_DAYS_MS: i64 = 7 * 24 * 3_600_000;
const HORIZON_MS: i64 = (PaidAccountRunwayEngine::HORIZON_DAYS as i64) * 24 * 3_600_000;

struct PaidEntry<'a> {
    account: &'a Account,
    effective_quota: QuotaData,
    tier: NormalizedTier,
    multiplier: f64,
}

#[derive(Clone)]
struct CapacityBaseline {
    source: RunwayCapacitySource,
    pro_five_hour_usd: f64,
    pro_weekly_usd: f64,
    span_hours: Option<f64>,
    weekly_drop: f64,
    five_hour_drop: f64,
    confidence: Option<String>,
}

struct BuiltPool {
    accounts: Vec<SimAccount>,
    total_immediate_avail: f64,
    total_short_cap: f64,
    total_weekly_cap: f64,
    total_pending_deduction_usd: f64,
}

struct ExtractedQuota {
    short_fraction: f64,
    short_reset_at_ms: Option<i64>,
    weekly_fraction: f64,
    weekly_reset_at_ms: Option<i64>,
    has_weekly_window: bool,
}

#[derive(Clone)]
struct SimAccount {
    account_id: String,
    email: String,
    tier_label: String,
    tier_class: TierClass,
    tier_sort_rank: i32,
    multiplier: f64,
    short_fraction: f64,
    weekly_fraction: f64,
    has_weekly_window: bool,
    short_rem: f64,
    short_cap: f64,
    short_reset_at: Option<i64>,
    weekly_rem: f64,
    weekly_cap: f64,
    weekly_reset_at: Option<i64>,
    initial_immediate_avail: f64,
    pending_local_deduction_usd: f64,
    is_weekly_blocked_now: bool,
}

impl SimAccount {
    fn available_now(&self) -> f64 {
        if self.has_weekly_window {
            self.short_rem.min(self.weekly_rem)
        } else {
            self.short_rem
        }
    }

    fn next_binding_reset(&self) -> i64 {
        if !self.has_weekly_window {
            return self.short_reset_at.unwrap_or(i64::MAX);
        }
        if self.weekly_rem < self.short_rem - USD_EPSILON {
            self.weekly_reset_at.unwrap_or(i64::MAX)
        } else if (self.weekly_rem - self.short_rem).abs() <= USD_EPSILON {
            self.weekly_reset_at
                .unwrap_or(i64::MAX)
                .min(self.short_reset_at.unwrap_or(i64::MAX))
        } else {
            self.short_reset_at.unwrap_or(i64::MAX)
        }
    }
}

struct SimResult {
    continuous_hours: f64,
    is_sustainable: bool,
    exhausted_at_ms: Option<i64>,
    next_recovery_at_ms: Option<i64>,
    bottleneck: RunwayBottleneck,
}

struct PoolEvaluation {
    pool: RunwayQuotaPool,
    usd_per_hour: f64,
    baseline: CapacityBaseline,
    accounts: Vec<SimAccount>,
    total_immediate_avail: f64,
    total_short_cap: f64,
    total_weekly_cap: f64,
    total_pending_deduction_usd: f64,
    stock_hours: f64,
    load_ratio: Option<f64>,
    sim: SimResult,
}

/// 基于已管理付费账号（自动忽略免费账号）与实时 Token 消耗速度的可用时长预估引擎。
pub struct PaidAccountRunwayEngine;

impl PaidAccountRunwayEngine {
    pub const DEFAULT_PRO_FIVE_HOUR_USD: f64 = 12.0;
    pub const DEFAULT_PRO_WEEKLY_USD: f64 = 48.0;
    pub const HORIZON_DAYS: i32 = 30;

    pub fn estimate_now(
        accounts: &[Account],
        calls: &[TokenCallRecord],
        calibration: Option<&QuotaCalibrationResult>,
        window_selection: RunwayBurnRateWindow,
        current_account_id: Option<&str>,
    ) -> PaidAccountRunwayEstimate {
        Self::estimate(
            accounts,
            calls,
            calibration,
            window_selection,
            current_account_id,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn estimate(
        accounts: &[Account],
        calls: &[TokenCallRecord],
        calibration: Option<&QuotaCalibrationResult>,
        window_selection: RunwayBurnRateWindow,
        current_account_id: Option<&str>,
        now_ms: i64,
    ) -> PaidAccountRunwayEstimate {
        let start_of_today_ms = local_start_of_day_ms(now_ms);
        Self::estimate_with_day_start(
            accounts,
            calls,
            calibration,
            window_selection,
            current_account_id,
            now_ms,
            start_of_today_ms,
        )
    }

    pub fn estimate_with_day_start(
        accounts: &[Account],
        calls: &[TokenCallRecord],
        calibration: Option<&QuotaCalibrationResult>,
        window_selection: RunwayBurnRateWindow,
        current_account_id: Option<&str>,
        now_ms: i64,
        start_of_today_ms: i64,
    ) -> PaidAccountRunwayEstimate {
        // 1. Compute real-time burn rate snapshots (including per-pool rates)
        let instant_15m = Self::compute_burn_rate_with_day_start(
            calls,
            RunwayBurnRateWindow::Last15Minutes,
            now_ms,
            start_of_today_ms,
        );
        let active_rate = if window_selection != RunwayBurnRateWindow::Auto {
            Self::compute_burn_rate_with_day_start(
                calls,
                window_selection,
                now_ms,
                start_of_today_ms,
            )
        } else {
            let candidates = [
                RunwayBurnRateWindow::Last1Hour,
                RunwayBurnRateWindow::Today,
                RunwayBurnRateWindow::Last24Hours,
                RunwayBurnRateWindow::Last7Days,
            ];
            let mut found = None;
            for win in candidates {
                let snap =
                    Self::compute_burn_rate_with_day_start(calls, win, now_ms, start_of_today_ms);
                if snap.has_usage() && snap.usd_per_hour > USD_EPSILON {
                    found = Some(snap);
                    break;
                }
            }
            found.unwrap_or_else(|| {
                Self::compute_burn_rate_with_day_start(
                    calls,
                    RunwayBurnRateWindow::Last1Hour,
                    now_ms,
                    start_of_today_ms,
                )
            })
        };

        // 2. Pre-filter paid accounts once (strictly ignore free / unknown / disabled / forbidden / error)
        let mut ignored_free_count: i32 = 0;
        let mut ignored_unknown_count: i32 = 0;
        let mut unavailable_paid_count: i32 = 0;
        let mut paid_entries: Vec<PaidEntry<'_>> = Vec::new();
        let mut tier_counts: HashMap<String, (i32, f64, i32)> = HashMap::new();

        for acc in accounts {
            let eff_quota = acc
                .quota
                .as_ref()
                .map(|q| QuotaProjection::effective_at(q, now_ms));
            let raw_tier = eff_quota
                .as_ref()
                .and_then(|q| q.subscription_tier.as_deref())
                .or_else(|| acc.quota.as_ref().and_then(|q| q.subscription_tier.as_deref()))
                .or_else(|| acc.quota.as_ref().and_then(|q| q.tier_id.as_deref()));
            let tier = TierNormalizer::normalize(raw_tier);

            match tier.tier_class {
                TierClass::Free => {
                    ignored_free_count += 1;
                    continue;
                }
                TierClass::Unknown => {
                    ignored_unknown_count += 1;
                    continue;
                }
                TierClass::Pro | TierClass::Ultra => {}
            }

            if acc.disabled || acc.pending_oauth || acc.quota_error.is_some() {
                unavailable_paid_count += 1;
                continue;
            }
            let Some(q) = eff_quota else {
                unavailable_paid_count += 1;
                continue;
            };
            if q.is_forbidden {
                unavailable_paid_count += 1;
                continue;
            }

            let multiplier = Self::capacity_multiplier(&tier);
            let entry_tc = tier_counts
                .entry(tier.label.clone())
                .or_insert((0, multiplier, tier.sort_rank()));
            entry_tc.0 += 1;

            paid_entries.push(PaidEntry {
                account: acc,
                effective_quota: q,
                tier,
                multiplier,
            });
        }

        let mut tier_rows: Vec<(i32, PaidAccountTierSummary)> = tier_counts
            .into_iter()
            .map(|(label, (count, multiplier, rank))| {
                (
                    rank,
                    PaidAccountTierSummary {
                        label,
                        count,
                        multiplier,
                    },
                )
            })
            .collect();
        tier_rows.sort_by(|a, b| {
            a.0.cmp(&b.0).then_with(|| {
                b.1.multiplier
                    .partial_cmp(&a.1.multiplier)
                    .unwrap_or(Ordering::Equal)
            })
        });
        let tier_breakdown: Vec<PaidAccountTierSummary> =
            tier_rows.into_iter().map(|(_, s)| s).collect();

        let default_baseline =
            Self::resolve_capacity_baseline(calibration, active_rate.dominant_pool());
        let horizon_hours = (Self::HORIZON_DAYS * 24) as f64;

        // Guard: no eligible paid accounts
        if paid_entries.is_empty() {
            let reason = if accounts.is_empty() {
                "尚未添加任何账号".to_string()
            } else if ignored_free_count > 0 && unavailable_paid_count == 0 {
                format!(
                    "当前仅检测到 {} 个免费账号（已按规则忽略），暂无可用付费账号",
                    ignored_free_count
                )
            } else if unavailable_paid_count > 0 {
                format!(
                    "已忽略 {} 个免费账号，其余 {} 个付费账号当前不可用（禁用/待授权/配额异常）",
                    ignored_free_count, unavailable_paid_count
                )
            } else {
                "暂无已识别套餐的可用付费账号，请先刷新账号配额".to_string()
            };
            return PaidAccountRunwayEstimate {
                generated_at_ms: now_ms,
                requested_window: window_selection,
                binding_pool: active_rate.dominant_pool(),
                active_burn_rate: active_rate,
                instant_15m_burn_rate: instant_15m,
                binding_pool_usd_per_hour: 0.0,
                capacity_source: default_baseline.source,
                pro_five_hour_capacity_usd: default_baseline.pro_five_hour_usd,
                pro_weekly_capacity_usd: default_baseline.pro_weekly_usd,
                calibration_span_hours: default_baseline.span_hours,
                calibration_weekly_drop: default_baseline.weekly_drop,
                calibration_five_hour_drop: default_baseline.five_hour_drop,
                calibration_confidence: default_baseline.confidence,
                pending_local_deduction_usd: 0.0,
                total_managed_accounts: accounts.len() as i32,
                eligible_paid_count: 0,
                ignored_free_count,
                ignored_unknown_count,
                unavailable_paid_count,
                tier_breakdown,
                total_immediate_available_usd: 0.0,
                total_short_pool_capacity_usd: 0.0,
                total_weekly_pool_capacity_usd: 0.0,
                weekly_regen_usd_per_hour: 0.0,
                steady_state_load_ratio: None,
                stock_runway_hours: None,
                continuous_runway_hours: None,
                is_sustainable: false,
                horizon_hours,
                estimated_exhausted_at_ms: None,
                next_recovery_at_ms: None,
                bottleneck: RunwayBottleneck::None,
                health_level: RunwayHealthLevel::Unavailable,
                unavailable_reason: Some(reason),
                account_contributions: Vec::new(),
            };
        }

        // Guard: no burn rate data in selected / fallback window
        if !active_rate.has_usage() || active_rate.usd_per_hour <= USD_EPSILON {
            let gemini_pool_eval = Self::build_pool_accounts(
                &paid_entries,
                RunwayQuotaPool::Gemini,
                &default_baseline,
                calls,
                current_account_id,
                now_ms,
            );
            let contributions = Self::make_contributions(&gemini_pool_eval.accounts, None);
            let reason = if window_selection == RunwayBurnRateWindow::Auto {
                "近 7 天暂无有效 Token 消耗记录，开始对话或刷新扫描后自动计算可用时长".to_string()
            } else {
                format!(
                    "「{}」内暂无 Token 消耗记录，可切换其他速率窗口查看",
                    window_selection.label()
                )
            };
            return PaidAccountRunwayEstimate {
                generated_at_ms: now_ms,
                requested_window: window_selection,
                active_burn_rate: active_rate,
                instant_15m_burn_rate: instant_15m,
                binding_pool: RunwayQuotaPool::Gemini,
                binding_pool_usd_per_hour: 0.0,
                capacity_source: default_baseline.source,
                pro_five_hour_capacity_usd: default_baseline.pro_five_hour_usd,
                pro_weekly_capacity_usd: default_baseline.pro_weekly_usd,
                calibration_span_hours: default_baseline.span_hours,
                calibration_weekly_drop: default_baseline.weekly_drop,
                calibration_five_hour_drop: default_baseline.five_hour_drop,
                calibration_confidence: default_baseline.confidence,
                pending_local_deduction_usd: gemini_pool_eval.total_pending_deduction_usd,
                total_managed_accounts: accounts.len() as i32,
                eligible_paid_count: paid_entries.len() as i32,
                ignored_free_count,
                ignored_unknown_count,
                unavailable_paid_count,
                tier_breakdown,
                total_immediate_available_usd: gemini_pool_eval.total_immediate_avail,
                total_short_pool_capacity_usd: gemini_pool_eval.total_short_cap,
                total_weekly_pool_capacity_usd: gemini_pool_eval.total_weekly_cap,
                weekly_regen_usd_per_hour: gemini_pool_eval.total_weekly_cap / 168.0,
                steady_state_load_ratio: None,
                stock_runway_hours: None,
                continuous_runway_hours: None,
                is_sustainable: false,
                horizon_hours,
                estimated_exhausted_at_ms: None,
                next_recovery_at_ms: None,
                bottleneck: RunwayBottleneck::None,
                health_level: RunwayHealthLevel::Unavailable,
                unavailable_reason: Some(reason),
                account_contributions: contributions,
            };
        }

        // 3. Evaluate each active pool independently (Gemini shared pool & Claude/3P pool)
        // If only Carbon/other models were used, fall back to Gemini pool with overall usdPerHour.
        let mut active_pools: Vec<(RunwayQuotaPool, f64)> = Vec::new();
        if active_rate.gemini_usd_per_hour > USD_EPSILON {
            active_pools.push((RunwayQuotaPool::Gemini, active_rate.gemini_usd_per_hour));
        }
        if active_rate.claude_usd_per_hour > USD_EPSILON {
            active_pools.push((RunwayQuotaPool::Claude, active_rate.claude_usd_per_hour));
        }
        if active_pools.is_empty() {
            active_pools.push((RunwayQuotaPool::Gemini, active_rate.usd_per_hour));
        }

        let mut evals: Vec<PoolEvaluation> = Vec::with_capacity(active_pools.len());
        for (pool, usd_per_hour) in active_pools {
            let baseline = Self::resolve_capacity_baseline(calibration, pool);
            let built = Self::build_pool_accounts(
                &paid_entries,
                pool,
                &baseline,
                calls,
                current_account_id,
                now_ms,
            );
            let stock_hours = built.total_immediate_avail / usd_per_hour;
            let weekly_regen = built.total_weekly_cap / 168.0;
            let load_ratio = if weekly_regen > USD_EPSILON {
                Some(usd_per_hour / weekly_regen)
            } else {
                None
            };
            let sim = Self::simulate_continuous_runway(&built.accounts, usd_per_hour, now_ms);
            evals.push(PoolEvaluation {
                pool,
                usd_per_hour,
                baseline,
                accounts: built.accounts,
                total_immediate_avail: built.total_immediate_avail,
                total_short_cap: built.total_short_cap,
                total_weekly_cap: built.total_weekly_cap,
                total_pending_deduction_usd: built.total_pending_deduction_usd,
                stock_hours,
                load_ratio,
                sim,
            });
        }

        // Pick the binding (most constrained) pool: shortest continuous runway first, then highest load ratio
        evals.sort_by(|lhs, rhs| {
            if lhs.sim.is_sustainable != rhs.sim.is_sustainable {
                return if !lhs.sim.is_sustainable {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if !lhs.sim.is_sustainable {
                return lhs
                    .sim
                    .continuous_hours
                    .partial_cmp(&rhs.sim.continuous_hours)
                    .unwrap_or(Ordering::Equal);
            }
            rhs.load_ratio
                .unwrap_or(0.0)
                .partial_cmp(&lhs.load_ratio.unwrap_or(0.0))
                .unwrap_or(Ordering::Equal)
        });
        let chosen = evals.into_iter().next().unwrap();

        let contributions = Self::make_contributions(&chosen.accounts, Some(chosen.usd_per_hour));
        let health = if chosen.sim.is_sustainable {
            RunwayHealthLevel::Sustainable
        } else {
            let h = chosen.sim.continuous_hours;
            if h >= 48.0 {
                RunwayHealthLevel::Healthy
            } else if h >= 8.0 {
                RunwayHealthLevel::Warning
            } else {
                RunwayHealthLevel::Critical
            }
        };

        PaidAccountRunwayEstimate {
            generated_at_ms: now_ms,
            requested_window: window_selection,
            active_burn_rate: active_rate,
            instant_15m_burn_rate: instant_15m,
            binding_pool: chosen.pool,
            binding_pool_usd_per_hour: chosen.usd_per_hour,
            capacity_source: chosen.baseline.source,
            pro_five_hour_capacity_usd: chosen.baseline.pro_five_hour_usd,
            pro_weekly_capacity_usd: chosen.baseline.pro_weekly_usd,
            calibration_span_hours: chosen.baseline.span_hours,
            calibration_weekly_drop: chosen.baseline.weekly_drop,
            calibration_five_hour_drop: chosen.baseline.five_hour_drop,
            calibration_confidence: chosen.baseline.confidence,
            pending_local_deduction_usd: chosen.total_pending_deduction_usd,
            total_managed_accounts: accounts.len() as i32,
            eligible_paid_count: paid_entries.len() as i32,
            ignored_free_count,
            ignored_unknown_count,
            unavailable_paid_count,
            tier_breakdown,
            total_immediate_available_usd: chosen.total_immediate_avail,
            total_short_pool_capacity_usd: chosen.total_short_cap,
            total_weekly_pool_capacity_usd: chosen.total_weekly_cap,
            weekly_regen_usd_per_hour: chosen.total_weekly_cap / 168.0,
            steady_state_load_ratio: chosen.load_ratio,
            stock_runway_hours: Some(chosen.stock_hours),
            continuous_runway_hours: Some(chosen.sim.continuous_hours),
            is_sustainable: chosen.sim.is_sustainable,
            horizon_hours,
            estimated_exhausted_at_ms: chosen.sim.exhausted_at_ms,
            next_recovery_at_ms: chosen.sim.next_recovery_at_ms,
            bottleneck: chosen.sim.bottleneck,
            health_level: health,
            unavailable_reason: None,
            account_contributions: contributions,
        }
    }

    // MARK: - Pool Classification & Burn Rate Calculation

    pub fn quota_pool(model_id: &str) -> Option<RunwayQuotaPool> {
        let lower = model_id.trim().to_lowercase();
        if lower.starts_with("claude-") || lower == "gpt-oss-120b-medium" || lower.starts_with("3p")
        {
            return Some(RunwayQuotaPool::Claude);
        }
        if (lower.starts_with("gemini-") || lower.contains("orchestrator"))
            && !lower.contains("carbon")
        {
            return Some(RunwayQuotaPool::Gemini);
        }
        None
    }

    pub fn compute_burn_rate(
        calls: &[TokenCallRecord],
        window: RunwayBurnRateWindow,
        now_ms: i64,
    ) -> RunwayBurnRateSnapshot {
        let start_of_today_ms = local_start_of_day_ms(now_ms);
        Self::compute_burn_rate_with_day_start(calls, window, now_ms, start_of_today_ms)
    }

    pub fn compute_burn_rate_with_day_start(
        calls: &[TokenCallRecord],
        window: RunwayBurnRateWindow,
        now_ms: i64,
        start_of_today_ms: i64,
    ) -> RunwayBurnRateSnapshot {
        let resolved_window = if window == RunwayBurnRateWindow::Auto {
            RunwayBurnRateWindow::Last1Hour
        } else {
            window
        };

        let (window_start_ms, effective_hours) = match resolved_window {
            RunwayBurnRateWindow::Last15Minutes => (now_ms - 15 * 60 * 1000, 0.25),
            RunwayBurnRateWindow::Last1Hour | RunwayBurnRateWindow::Auto => (now_ms - HOUR_MS, 1.0),
            RunwayBurnRateWindow::Today => {
                let elapsed_hours = (now_ms - start_of_today_ms).max(0) as f64 / HOUR_MS as f64;
                (start_of_today_ms, elapsed_hours.max(0.25))
            }
            RunwayBurnRateWindow::Last24Hours => (now_ms - 24 * HOUR_MS, 24.0),
            RunwayBurnRateWindow::Last7Days => (now_ms - SEVEN_DAYS_MS, 168.0),
        };

        let upper_bound_ms = now_ms + 60_000;
        let mut count: i64 = 0;
        let mut total_tok: u64 = 0;
        let mut non_cache_tok: u64 = 0;
        let mut total_usd = 0.0;
        let mut gemini_usd = 0.0;
        let mut claude_usd = 0.0;

        for call in calls {
            if call.timestamp_ms < window_start_ms || call.timestamp_ms > upper_bound_ms {
                continue;
            }
            count += 1;
            let exact = call.exact;
            total_tok = total_tok.wrapping_add(exact.total_tokens());
            non_cache_tok = non_cache_tok.wrapping_add(
                exact
                    .input_tokens
                    .wrapping_add(exact.output_tokens)
                    .wrapping_add(exact.thinking_tokens),
            );
            let call_cost = if call.cost_usd > 0.0 {
                call.cost_usd
            } else if exact.total_tokens() > 0 {
                TokenPricing::calculate_cost(&exact, &call.model_id, Some(call.timestamp_ms))
                    .cost_usd
            } else {
                0.0
            };
            total_usd += call_cost;
            match Self::quota_pool(&call.model_id) {
                Some(RunwayQuotaPool::Gemini) => gemini_usd += call_cost,
                Some(RunwayQuotaPool::Claude) => claude_usd += call_cost,
                None => {}
            }
        }

        RunwayBurnRateSnapshot {
            window: resolved_window,
            window_start_ms,
            window_end_ms: now_ms,
            effective_hours,
            call_count: count,
            total_tokens: total_tok,
            non_cache_tokens: non_cache_tok,
            total_cost_usd: total_usd,
            tokens_per_hour: total_tok as f64 / effective_hours,
            non_cache_tokens_per_hour: non_cache_tok as f64 / effective_hours,
            usd_per_hour: total_usd / effective_hours,
            calls_per_hour: count as f64 / effective_hours,
            gemini_usd_per_hour: gemini_usd / effective_hours,
            claude_usd_per_hour: claude_usd / effective_hours,
        }
    }

    // MARK: - Tier Capacity & Pool Account Construction

    pub fn capacity_multiplier(tier: &NormalizedTier) -> f64 {
        let upper = tier.label.to_uppercase();
        match tier.tier_class {
            TierClass::Ultra => {
                if upper.contains("20X") {
                    20.0
                } else if upper.contains("5X") {
                    5.0
                } else {
                    10.0
                }
            }
            TierClass::Pro => {
                if tier.is_plus() {
                    0.5
                } else {
                    1.0
                }
            }
            TierClass::Free | TierClass::Unknown => 0.0,
        }
    }

    fn resolve_capacity_baseline(
        calibration: Option<&QuotaCalibrationResult>,
        pool: RunwayQuotaPool,
    ) -> CapacityBaseline {
        if let Some(cal) = calibration {
            if !cal.cross_account_contaminated {
                let span = (cal.calibration_span_hours > 0.0).then_some(cal.calibration_span_hours);
                if pool == RunwayQuotaPool::Claude
                    && (cal.third_party_weekly_drop >= 5.0
                        || cal.third_party_five_hour_drop >= 10.0)
                {
                    if let Some(wk_usd) = cal.best_third_party_weekly_usd {
                        if wk_usd.is_finite() && (5.0..=2500.0).contains(&wk_usd) {
                            let raw_5h = cal
                                .best_third_party_five_hour_usd
                                .unwrap_or(wk_usd / 4.0);
                            let clamped_5h = raw_5h.max(wk_usd * 0.1).min(wk_usd);
                            return CapacityBaseline {
                                source: RunwayCapacitySource::Calibrated,
                                pro_five_hour_usd: clamped_5h,
                                pro_weekly_usd: wk_usd,
                                span_hours: span,
                                weekly_drop: cal.third_party_weekly_drop,
                                five_hour_drop: cal.third_party_five_hour_drop,
                                confidence: Some(cal.confidence.clone()),
                            };
                        }
                    }
                }

                if cal.weekly_drop >= 5.0 || cal.five_hour_drop >= 10.0 {
                    if let Some(wk_usd) = cal.best_weekly_usd {
                        if wk_usd.is_finite() && (5.0..=2500.0).contains(&wk_usd) {
                            let raw_5h = cal.best_five_hour_usd.unwrap_or(wk_usd / 4.0);
                            let clamped_5h = raw_5h.max(wk_usd * 0.1).min(wk_usd);
                            return CapacityBaseline {
                                source: RunwayCapacitySource::Calibrated,
                                pro_five_hour_usd: clamped_5h,
                                pro_weekly_usd: wk_usd,
                                span_hours: span,
                                weekly_drop: cal.weekly_drop,
                                five_hour_drop: cal.five_hour_drop,
                                confidence: Some(cal.confidence.clone()),
                            };
                        }
                    }
                }
            }
        }

        CapacityBaseline {
            source: RunwayCapacitySource::PriorEstimate,
            pro_five_hour_usd: Self::DEFAULT_PRO_FIVE_HOUR_USD,
            pro_weekly_usd: Self::DEFAULT_PRO_WEEKLY_USD,
            span_hours: None,
            weekly_drop: 0.0,
            five_hour_drop: 0.0,
            confidence: None,
        }
    }

    fn build_pool_accounts(
        paid_entries: &[PaidEntry<'_>],
        pool: RunwayQuotaPool,
        baseline: &CapacityBaseline,
        calls: &[TokenCallRecord],
        current_account_id: Option<&str>,
        now_ms: i64,
    ) -> BuiltPool {
        let mut sim_accounts: Vec<SimAccount> = Vec::with_capacity(paid_entries.len());
        let mut total_pending_deduction = 0.0;

        for entry in paid_entries {
            let acc = entry.account;
            let q = &entry.effective_quota;
            let extracted = Self::extract_quota_windows(q, pool, now_ms);

            let short_cap = baseline.pro_five_hour_usd * entry.multiplier;
            let weekly_cap = baseline.pro_weekly_usd * entry.multiplier;
            let mut short_rem = extracted.short_fraction * short_cap;
            let mut weekly_rem = if extracted.has_weekly_window {
                extracted.weekly_fraction * weekly_cap
            } else {
                weekly_cap
            };
            let mut pending_deduction = 0.0;

            // Apply local unreported spend deduction for the currently active account since its last quota refresh
            if current_account_id == Some(acc.id.as_str()) {
                let updated_sec = q.quota_summary_updated_at.unwrap_or(q.last_updated);
                let updated_ms = if updated_sec > 10_000_000_000 {
                    updated_sec
                } else {
                    updated_sec * 1000
                };
                if updated_ms > 0 && updated_ms < now_ms && (now_ms - updated_ms) <= FIVE_HOURS_MS {
                    let unreported =
                        Self::compute_unreported_spend_usd(calls, pool, updated_ms, now_ms);
                    if unreported > USD_EPSILON {
                        let pre_avail = if extracted.has_weekly_window {
                            short_rem.min(weekly_rem)
                        } else {
                            short_rem
                        };
                        pending_deduction = pre_avail.min(unreported);
                        short_rem = (short_rem - unreported).max(0.0);
                        if extracted.has_weekly_window {
                            weekly_rem = (weekly_rem - unreported).max(0.0);
                        }
                        total_pending_deduction += pending_deduction;
                    }
                }
            }

            let adj_short_frac = if short_cap > USD_EPSILON {
                (short_rem / short_cap).clamp(0.0, 1.0)
            } else {
                extracted.short_fraction
            };
            let adj_weekly_frac = if extracted.has_weekly_window && weekly_cap > USD_EPSILON {
                (weekly_rem / weekly_cap).clamp(0.0, 1.0)
            } else {
                extracted.weekly_fraction
            };
            let immediate_avail = if extracted.has_weekly_window {
                short_rem.min(weekly_rem)
            } else {
                short_rem
            };

            sim_accounts.push(SimAccount {
                account_id: acc.id.clone(),
                email: acc.email.clone(),
                tier_label: entry.tier.label.clone(),
                tier_class: entry.tier.tier_class,
                tier_sort_rank: entry.tier.sort_rank(),
                multiplier: entry.multiplier,
                short_fraction: adj_short_frac,
                weekly_fraction: adj_weekly_frac,
                has_weekly_window: extracted.has_weekly_window,
                short_rem,
                short_cap,
                short_reset_at: extracted.short_reset_at_ms,
                weekly_rem,
                weekly_cap,
                weekly_reset_at: extracted.weekly_reset_at_ms,
                initial_immediate_avail: immediate_avail,
                pending_local_deduction_usd: pending_deduction,
                is_weekly_blocked_now: extracted.has_weekly_window && adj_weekly_frac <= 0.0001,
            });
        }

        let total_immediate_avail = sim_accounts
            .iter()
            .map(|a| a.initial_immediate_avail)
            .sum();
        let total_short_cap = sim_accounts.iter().map(|a| a.short_cap).sum();
        let total_weekly_cap = sim_accounts.iter().map(|a| a.weekly_cap).sum();

        BuiltPool {
            accounts: sim_accounts,
            total_immediate_avail,
            total_short_cap,
            total_weekly_cap,
            total_pending_deduction_usd: total_pending_deduction,
        }
    }

    fn compute_unreported_spend_usd(
        calls: &[TokenCallRecord],
        pool: RunwayQuotaPool,
        after_ms: i64,
        now_ms: i64,
    ) -> f64 {
        let upper = now_ms + 60_000;
        let mut sum = 0.0;
        for call in calls {
            if call.timestamp_ms <= after_ms || call.timestamp_ms > upper {
                continue;
            }
            if Self::quota_pool(&call.model_id) != Some(pool) {
                continue;
            }
            if call.cost_usd > 0.0 {
                sum += call.cost_usd;
            } else if call.exact.total_tokens() > 0 {
                sum += TokenPricing::calculate_cost(
                    &call.exact,
                    &call.model_id,
                    Some(call.timestamp_ms),
                )
                .cost_usd;
            }
        }
        sum
    }

    fn make_contributions(
        sim_accounts: &[SimAccount],
        usd_per_hour: Option<f64>,
    ) -> Vec<PaidAccountRunwayContribution> {
        let mut sorted: Vec<&SimAccount> = sim_accounts.iter().collect();
        sorted.sort_by(|a, b| {
            if a.tier_sort_rank != b.tier_sort_rank {
                return a.tier_sort_rank.cmp(&b.tier_sort_rank);
            }
            if (a.initial_immediate_avail - b.initial_immediate_avail).abs() > USD_EPSILON {
                return b
                    .initial_immediate_avail
                    .partial_cmp(&a.initial_immediate_avail)
                    .unwrap_or(Ordering::Equal);
            }
            a.email.to_lowercase().cmp(&b.email.to_lowercase())
        });

        sorted
            .into_iter()
            .map(|s| {
                let stock_hours = usd_per_hour
                    .filter(|&r| r > USD_EPSILON)
                    .map(|r| s.initial_immediate_avail / r);
                PaidAccountRunwayContribution {
                    account_id: s.account_id.clone(),
                    email: s.email.clone(),
                    tier_label: s.tier_label.clone(),
                    tier_class: s.tier_class,
                    capacity_multiplier: s.multiplier,
                    short_fraction: s.short_fraction,
                    weekly_fraction: s.weekly_fraction,
                    has_weekly_window: s.has_weekly_window,
                    short_reset_at_ms: s.short_reset_at,
                    weekly_reset_at_ms: s.weekly_reset_at,
                    short_capacity_usd: s.short_cap,
                    weekly_capacity_usd: s.weekly_cap,
                    immediate_available_usd: s.initial_immediate_avail,
                    pending_local_deduction_usd: s.pending_local_deduction_usd,
                    stock_runway_hours: stock_hours,
                    is_exhausted_now: s.initial_immediate_avail <= USD_EPSILON,
                    is_weekly_blocked_now: s.is_weekly_blocked_now,
                }
            })
            .collect()
    }

    fn extract_quota_windows(
        q: &QuotaData,
        pool: RunwayQuotaPool,
        now_ms: i64,
    ) -> ExtractedQuota {
        let summary_windows: Vec<&QuotaSummaryWindow> = q
            .quota_summary_groups
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .flat_map(|g| g.windows.iter())
            .filter(|w| !ModelGroupSettings::is_retired_model(&w.id))
            .collect();

        let parse_future_reset = |raw: &str| -> Option<i64> {
            let ms = QuotaProjection::parse_rfc3339_ms(raw)?;
            (ms > now_ms).then_some(ms)
        };

        let fraction = |w: &QuotaSummaryWindow| -> f64 {
            if w.summary_exhausted == Some(true) {
                return 0.0;
            }
            (w.percentage as f64 / 100.0).clamp(0.0, 1.0)
        };

        let is_weekly = |w: &QuotaSummaryWindow| -> bool {
            let p = w.period.to_lowercase();
            let id = w.id.to_lowercase();
            p.contains("week") || p == "7d" || id.contains("weekly")
        };

        let matches_pool = |id: &str| -> bool {
            let l = id.to_lowercase();
            match pool {
                RunwayQuotaPool::Gemini => l.contains("gemini") && !l.contains("carbon"),
                RunwayQuotaPool::Claude => {
                    l.contains("claude")
                        || l.starts_with("3p")
                        || l.contains("3p-")
                        || l.contains("3p:")
                }
            }
        };

        if !summary_windows.is_empty() {
            let weekly_wins: Vec<&QuotaSummaryWindow> = summary_windows
                .iter()
                .copied()
                .filter(|w| is_weekly(w))
                .collect();
            let short_wins: Vec<&QuotaSummaryWindow> = summary_windows
                .iter()
                .copied()
                .filter(|w| !is_weekly(w))
                .collect();

            let chosen_short: Option<&QuotaSummaryWindow> = match pool {
                RunwayQuotaPool::Gemini => short_wins
                    .iter()
                    .copied()
                    .find(|w| {
                        let id = w.id.to_lowercase();
                        id == "gemini:5h" || id == "gemini-5h"
                    })
                    .or_else(|| short_wins.iter().copied().find(|w| matches_pool(&w.id)))
                    .or_else(|| short_wins.first().copied()),
                RunwayQuotaPool::Claude => short_wins
                    .iter()
                    .copied()
                    .find(|w| {
                        let id = w.id.to_lowercase();
                        id == "claude:5h" || id == "3p-5h" || id == "3p:5h"
                    })
                    .or_else(|| short_wins.iter().copied().find(|w| matches_pool(&w.id)))
                    .or_else(|| short_wins.first().copied()),
            };

            let chosen_weekly: Option<&QuotaSummaryWindow> = match pool {
                RunwayQuotaPool::Gemini => weekly_wins
                    .iter()
                    .copied()
                    .find(|w| {
                        let id = w.id.to_lowercase();
                        id == "gemini:weekly" || id == "gemini-weekly"
                    })
                    .or_else(|| weekly_wins.iter().copied().find(|w| matches_pool(&w.id)))
                    .or_else(|| weekly_wins.first().copied()),
                RunwayQuotaPool::Claude => weekly_wins
                    .iter()
                    .copied()
                    .find(|w| {
                        let id = w.id.to_lowercase();
                        id == "claude:weekly" || id == "3p-weekly" || id == "3p:weekly"
                    })
                    .or_else(|| weekly_wins.iter().copied().find(|w| matches_pool(&w.id)))
                    .or_else(|| weekly_wins.first().copied()),
            };

            let (s_frac, s_reset) = if let Some(sw) = chosen_short {
                (fraction(sw), parse_future_reset(&sw.reset_time))
            } else if !short_wins.is_empty() {
                let sum: f64 = short_wins.iter().map(|w| fraction(w)).sum();
                let min_rst = short_wins
                    .iter()
                    .filter_map(|w| parse_future_reset(&w.reset_time))
                    .min();
                (sum / short_wins.len() as f64, min_rst)
            } else if let Some(wk) = chosen_weekly {
                (fraction(wk), parse_future_reset(&wk.reset_time))
            } else {
                (1.0, None)
            };

            if let Some(wk) = chosen_weekly {
                return ExtractedQuota {
                    short_fraction: s_frac,
                    short_reset_at_ms: s_reset,
                    weekly_fraction: fraction(wk),
                    weekly_reset_at_ms: parse_future_reset(&wk.reset_time),
                    has_weekly_window: true,
                };
            }

            return ExtractedQuota {
                short_fraction: s_frac,
                short_reset_at_ms: s_reset,
                weekly_fraction: 1.0,
                weekly_reset_at_ms: None,
                has_weekly_window: false,
            };
        }

        // Fallback to raw model list
        let active_models: Vec<_> = q
            .models
            .iter()
            .filter(|m| !ModelGroupSettings::is_retired_model(&m.name))
            .collect();
        if active_models.is_empty() {
            return ExtractedQuota {
                short_fraction: 1.0,
                short_reset_at_ms: None,
                weekly_fraction: 1.0,
                weekly_reset_at_ms: None,
                has_weekly_window: false,
            };
        }

        let pool_models: Vec<_> = active_models
            .iter()
            .copied()
            .filter(|m| matches_pool(&m.name))
            .collect();
        let target_models = if pool_models.is_empty() {
            active_models
        } else {
            pool_models
        };

        let weekly_models: Vec<_> = target_models
            .iter()
            .copied()
            .filter(|m| m.name.to_lowercase().contains("weekly"))
            .collect();
        let short_models: Vec<_> = target_models
            .iter()
            .copied()
            .filter(|m| !m.name.to_lowercase().contains("weekly"))
            .collect();

        let (short_frac, short_reset) = if !short_models.is_empty() {
            let sum: f64 = short_models
                .iter()
                .map(|m| {
                    if m.summary_exhausted == Some(true) {
                        0.0
                    } else {
                        m.percentage as f64 / 100.0
                    }
                })
                .sum();
            let min_rst = short_models
                .iter()
                .filter_map(|m| parse_future_reset(&m.reset_time))
                .min();
            (sum / short_models.len() as f64, min_rst)
        } else {
            let sum: f64 = weekly_models
                .iter()
                .map(|m| {
                    if m.summary_exhausted == Some(true) {
                        0.0
                    } else {
                        m.percentage as f64 / 100.0
                    }
                })
                .sum();
            let min_rst = weekly_models
                .iter()
                .filter_map(|m| parse_future_reset(&m.reset_time))
                .min();
            (sum / weekly_models.len().max(1) as f64, min_rst)
        };

        if !weekly_models.is_empty() {
            let sum: f64 = weekly_models
                .iter()
                .map(|m| {
                    if m.summary_exhausted == Some(true) {
                        0.0
                    } else {
                        m.percentage as f64 / 100.0
                    }
                })
                .sum();
            let wk_frac = sum / weekly_models.len() as f64;
            let wk_reset = weekly_models
                .iter()
                .filter_map(|m| parse_future_reset(&m.reset_time))
                .min();
            return ExtractedQuota {
                short_fraction: short_frac,
                short_reset_at_ms: short_reset,
                weekly_fraction: wk_frac,
                weekly_reset_at_ms: wk_reset,
                has_weekly_window: true,
            };
        }

        ExtractedQuota {
            short_fraction: short_frac,
            short_reset_at_ms: short_reset,
            weekly_fraction: 1.0,
            weekly_reset_at_ms: None,
            has_weekly_window: false,
        }
    }

    // MARK: - Event-Driven Continuous Runway Simulation

    fn simulate_continuous_runway(
        initial_accounts: &[SimAccount],
        usd_per_hour: f64,
        now_ms: i64,
    ) -> SimResult {
        let mut accs = initial_accounts.to_vec();
        let horizon_end_ms = now_ms + HORIZON_MS;
        let usd_per_ms = usd_per_hour / HOUR_MS as f64;
        let mut cursor = now_ms;
        let mut iterations = 0;
        let max_iterations = 4096;

        while cursor < horizon_end_ms && iterations < max_iterations {
            iterations += 1;

            // 1. Apply any resets occurring at or before cursor
            for a in &mut accs {
                if let Some(sr) = a.short_reset_at {
                    if sr <= cursor {
                        a.short_rem = a.short_cap;
                        a.short_reset_at = None;
                    }
                }
                if a.has_weekly_window {
                    if let Some(wr) = a.weekly_reset_at {
                        if wr <= cursor {
                            a.weekly_rem = a.weekly_cap;
                            a.weekly_reset_at = None;
                        }
                    }
                }
            }

            // 2. Determine next upcoming reset event timestamp (bounded by horizon_end_ms)
            let mut next_event_ms = horizon_end_ms;
            for a in &accs {
                if let Some(sr) = a.short_reset_at {
                    if sr > cursor && sr < next_event_ms {
                        next_event_ms = sr;
                    }
                }
                if a.has_weekly_window {
                    if let Some(wr) = a.weekly_reset_at {
                        if wr > cursor && wr < next_event_ms {
                            next_event_ms = wr;
                        }
                    }
                }
            }

            // 3. Total available USD right now across all paid accounts
            let total_avail: f64 = accs.iter().map(|a| a.available_now().max(0.0)).sum();
            if total_avail <= USD_EPSILON {
                let bottleneck = Self::classify_bottleneck(&accs);
                let next_recovery = Self::find_next_recovery_ms(&accs, cursor);
                return SimResult {
                    continuous_hours: (cursor - now_ms).max(0) as f64 / HOUR_MS as f64,
                    is_sustainable: false,
                    exhausted_at_ms: Some(cursor),
                    next_recovery_at_ms: next_recovery,
                    bottleneck,
                };
            }

            // 4. Consume along [cursor, effective_next_event_ms] one account at a time (EDF)
            let mut effective_next_event_ms = next_event_ms;
            if effective_next_event_ms <= cursor {
                cursor = effective_next_event_ms;
                continue;
            }

            let mut order: Vec<usize> = (0..accs.len()).collect();
            order.sort_by(|&lhs, &rhs| {
                let la = accs[lhs].next_binding_reset();
                let ra = accs[rhs].next_binding_reset();
                la.cmp(&ra)
                    .then_with(|| accs[lhs].account_id.cmp(&accs[rhs].account_id))
            });

            let mut local_cursor = cursor;

            for idx in order {
                if local_cursor >= effective_next_event_ms {
                    break;
                }
                let avail = accs[idx].available_now();
                if avail <= USD_EPSILON {
                    continue;
                }

                if accs[idx].short_reset_at.is_none() {
                    let sr = local_cursor + FIVE_HOURS_MS;
                    accs[idx].short_reset_at = Some(sr);
                    if sr < effective_next_event_ms {
                        effective_next_event_ms = sr;
                    }
                }
                if accs[idx].has_weekly_window && accs[idx].weekly_reset_at.is_none() {
                    let wr = local_cursor + SEVEN_DAYS_MS;
                    accs[idx].weekly_reset_at = Some(wr);
                    if wr < effective_next_event_ms {
                        effective_next_event_ms = wr;
                    }
                }

                let remaining_seg_demand =
                    (effective_next_event_ms - local_cursor) as f64 * usd_per_ms;
                if remaining_seg_demand <= USD_EPSILON {
                    local_cursor = effective_next_event_ms;
                    break;
                }

                let take = remaining_seg_demand.min(avail);
                accs[idx].short_rem = (accs[idx].short_rem - take).max(0.0);
                if accs[idx].has_weekly_window {
                    accs[idx].weekly_rem = (accs[idx].weekly_rem - take).max(0.0);
                }

                if take + USD_EPSILON >= remaining_seg_demand {
                    local_cursor = effective_next_event_ms;
                    break;
                } else {
                    let advanced_ms = (take / usd_per_ms).round() as i64;
                    local_cursor = effective_next_event_ms.min(local_cursor + advanced_ms.max(0));
                }
            }

            if local_cursor < effective_next_event_ms {
                let exhausted_at = local_cursor;
                let bottleneck = Self::classify_bottleneck(&accs);
                let next_recovery = Self::find_next_recovery_ms(&accs, exhausted_at);
                return SimResult {
                    continuous_hours: (exhausted_at - now_ms).max(0) as f64 / HOUR_MS as f64,
                    is_sustainable: false,
                    exhausted_at_ms: Some(exhausted_at),
                    next_recovery_at_ms: next_recovery,
                    bottleneck,
                };
            }

            cursor = effective_next_event_ms;
        }

        SimResult {
            continuous_hours: (Self::HORIZON_DAYS * 24) as f64,
            is_sustainable: true,
            exhausted_at_ms: None,
            next_recovery_at_ms: None,
            bottleneck: RunwayBottleneck::None,
        }
    }

    fn classify_bottleneck(accs: &[SimAccount]) -> RunwayBottleneck {
        let mut weekly_blocked = 0;
        let mut short_blocked_only = 0;
        for a in accs {
            if a.has_weekly_window && a.weekly_rem <= USD_EPSILON {
                weekly_blocked += 1;
            } else if a.short_rem <= USD_EPSILON {
                short_blocked_only += 1;
            }
        }
        if weekly_blocked > 0 && short_blocked_only == 0 {
            return RunwayBottleneck::WeeklyExhausted;
        }
        if short_blocked_only > 0 && weekly_blocked == 0 {
            return RunwayBottleneck::FiveHourRateLimited;
        }
        if weekly_blocked > 0 && short_blocked_only > 0 {
            return RunwayBottleneck::Mixed;
        }
        RunwayBottleneck::FiveHourRateLimited
    }

    fn find_next_recovery_ms(accs: &[SimAccount], after_ms: i64) -> Option<i64> {
        let mut earliest: Option<i64> = None;
        for a in accs {
            let candidate = if a.has_weekly_window && a.weekly_rem <= USD_EPSILON {
                a.weekly_reset_at.filter(|&wr| wr > after_ms)
            } else {
                a.short_reset_at.filter(|&sr| sr > after_ms)
            };
            if let Some(c) = candidate {
                earliest = Some(earliest.map_or(c, |e| e.min(c)));
            }
        }
        earliest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        ConversationSessionType, QuotaSummaryGroup, TokenMix, TokenTotals,
    };
    use chrono::DateTime;

    fn iso_ms(ms: i64) -> String {
        DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339()
    }

    fn make_call(
        conv_id: &str,
        timestamp_ms: i64,
        model_id: &str,
        exact: TokenTotals,
        cost_usd: f64,
    ) -> TokenCallRecord {
        TokenCallRecord {
            id: format!("{conv_id}-1"),
            conversation_id: conv_id.to_string(),
            conversation_title: conv_id.to_string(),
            session_type: ConversationSessionType::Main,
            source_kind: "desktop".to_string(),
            workspace_name: String::new(),
            workspace_path: String::new(),
            step_index: 1,
            timestamp_ms,
            model_id: model_id.to_string(),
            exact,
            estimated_output_tokens: 0,
            cost_usd,
            cache_savings_usd: 0.0,
            ttft_seconds: None,
        }
    }

    fn make_account(
        email: &str,
        tier: Option<&str>,
        disabled: bool,
        pct_5h: i32,
        pct_wk: i32,
        reset_5h: &str,
        reset_wk: &str,
    ) -> Account {
        let mut acc = Account::new(email);
        acc.disabled = disabled;
        acc.quota = Some(QuotaData {
            quota_summary_groups: Some(vec![QuotaSummaryGroup {
                id: "gemini".to_string(),
                name: "Gemini".to_string(),
                models: vec![],
                windows: vec![
                    QuotaSummaryWindow::new("gemini:5h", "5h", pct_5h, reset_5h, None),
                    QuotaSummaryWindow::new("gemini:weekly", "weekly", pct_wk, reset_wk, None),
                ],
            }]),
            subscription_tier: tier.map(ToString::to_string),
            ..QuotaData::default()
        });
        acc
    }

    #[test]
    fn strictly_ignores_free_unknown_and_disabled_accounts() {
        let now_ms: i64 = 1_797_300_000_000;
        let reset_5h = iso_ms(now_ms + 3 * HOUR_MS);
        let reset_wk = iso_ms(now_ms + 5 * 24 * HOUR_MS);

        let call = make_call(
            "c1",
            now_ms - 10 * 60_000,
            "gemini-4-neon",
            TokenTotals {
                input_tokens: 100_000,
                output_tokens: 20_000,
                ..TokenTotals::default()
            },
            2.0,
        );

        let free_only = PaidAccountRunwayEngine::estimate(
            &[
                make_account("f1@example.com", Some("free-tier"), false, 100, 100, &reset_5h, &reset_wk),
                make_account("f2@example.com", Some("standard-tier"), false, 100, 100, &reset_5h, &reset_wk),
                make_account("f3@example.com", Some("aida-tier"), false, 100, 100, &reset_5h, &reset_wk),
            ],
            std::slice::from_ref(&call),
            None,
            RunwayBurnRateWindow::Auto,
            None,
            now_ms,
        );
        assert_eq!(free_only.eligible_paid_count, 0);
        assert_eq!(free_only.ignored_free_count, 3);
        assert_eq!(free_only.health_level, RunwayHealthLevel::Unavailable);
        assert!(free_only.unavailable_reason.is_some());

        let mixed = PaidAccountRunwayEngine::estimate(
            &[
                make_account("free@example.com", Some("free-tier"), false, 100, 100, &reset_5h, &reset_wk),
                make_account("unknown@example.com", None, false, 100, 100, &reset_5h, &reset_wk),
                make_account("disabled-pro@example.com", Some("g1-pro-tier"), true, 100, 100, &reset_5h, &reset_wk),
                make_account("pro@example.com", Some("g1-pro-tier"), false, 50, 100, &reset_5h, &reset_wk),
                make_account("ultra5x@example.com", Some("g1-ultra-lite-tier"), false, 100, 100, &reset_5h, &reset_wk),
            ],
            &[call],
            None,
            RunwayBurnRateWindow::Auto,
            None,
            now_ms,
        );
        assert_eq!(mixed.eligible_paid_count, 2);
        assert_eq!(mixed.ignored_free_count, 1);
        assert_eq!(mixed.ignored_unknown_count, 1);
        assert_eq!(mixed.unavailable_paid_count, 1);
        assert!((mixed.total_immediate_available_usd - 66.0).abs() < 0.01);
        assert!((mixed.stock_runway_hours.unwrap_or(0.0) - 33.0).abs() < 0.01);
    }

    #[test]
    fn event_driven_reset_simulation_and_sustainability() {
        let now_ms: i64 = 1_797_300_000_000;
        let reset_5h = iso_ms(now_ms + 4 * HOUR_MS);
        let reset_wk = iso_ms(now_ms + 6 * 24 * HOUR_MS);
        let single_pro = make_account("pro@example.com", Some("g1-pro-tier"), false, 100, 100, &reset_5h, &reset_wk);

        // Heavy burn: $6/h -> 5h cap ($12) runs out in 2h before 4h reset
        let heavy_call = make_call(
            "c-heavy",
            now_ms - 15 * 60_000,
            "gemini-4-neon",
            TokenTotals {
                input_tokens: 500_000,
                output_tokens: 100_000,
                ..TokenTotals::default()
            },
            6.0,
        );
        let heavy = PaidAccountRunwayEngine::estimate(
            std::slice::from_ref(&single_pro),
            &[heavy_call],
            None,
            RunwayBurnRateWindow::Last1Hour,
            None,
            now_ms,
        );
        assert!(!heavy.is_sustainable);
        assert!((heavy.continuous_runway_hours.unwrap_or(0.0) - 2.0).abs() < 0.05);
        assert_eq!(heavy.bottleneck, RunwayBottleneck::FiveHourRateLimited);
        assert_eq!(heavy.next_recovery_at_ms, Some(now_ms + 4 * HOUR_MS));

        // Light burn: $0.20/h < $48/168h -> sustainable
        let light_call = make_call(
            "c-light",
            now_ms - 15 * 60_000,
            "gemini-4-hydrogen",
            TokenTotals {
                input_tokens: 50_000,
                output_tokens: 5_000,
                ..TokenTotals::default()
            },
            0.20,
        );
        let light = PaidAccountRunwayEngine::estimate(
            &[single_pro],
            &[light_call],
            None,
            RunwayBurnRateWindow::Last1Hour,
            None,
            now_ms,
        );
        assert!(light.is_sustainable);
        assert_eq!(light.health_level, RunwayHealthLevel::Sustainable);
        assert!(light.steady_state_load_ratio.unwrap_or(99.0) < 1.0);
    }

    #[test]
    fn auto_window_fallback_and_calibrated_baseline() {
        let now_ms: i64 = 1_797_300_000_000;
        let reset_5h = iso_ms(now_ms + 5 * HOUR_MS);
        let reset_wk = iso_ms(now_ms + 7 * 24 * HOUR_MS);
        let pro = make_account("pro@example.com", Some("g1-pro-tier"), false, 100, 100, &reset_5h, &reset_wk);

        let old_call = make_call(
            "c-old",
            now_ms - 48 * HOUR_MS,
            "gemini-4-neon",
            TokenTotals {
                input_tokens: 1_000_000,
                output_tokens: 200_000,
                ..TokenTotals::default()
            },
            16.8,
        );

        let cal = QuotaCalibrationResult {
            attribution_mode: "attributed".to_string(),
            cross_account_contaminated: false,
            confidence: "high".to_string(),
            weekly_drop: 45.0,
            five_hour_drop: 50.0,
            gemini_cost_usd: 36.0,
            third_party_cost_usd: 0.0,
            best_weekly_usd: Some(80.0),
            best_five_hour_usd: Some(20.0),
            mix_is_observed: true,
            token_mix: TokenMix {
                input: 0.1,
                output: 0.02,
                cache_read: 0.88,
                cache_write: 0.0,
            },
            benchmarks: vec![],
            calibration_span_hours: 168.0,
            third_party_weekly_drop: 0.0,
            third_party_five_hour_drop: 0.0,
            best_third_party_weekly_usd: None,
            best_third_party_five_hour_usd: None,
        };

        let est = PaidAccountRunwayEngine::estimate(
            &[pro],
            &[old_call],
            Some(&cal),
            RunwayBurnRateWindow::Auto,
            None,
            now_ms,
        );
        assert_eq!(est.active_burn_rate.window, RunwayBurnRateWindow::Last7Days);
        assert_eq!(est.capacity_source, RunwayCapacitySource::Calibrated);
        assert!((est.pro_five_hour_capacity_usd - 20.0).abs() < 0.01);
        assert!((est.pro_weekly_capacity_usd - 80.0).abs() < 0.01);
        assert!((est.stock_runway_hours.unwrap_or(0.0) - 200.0).abs() < 0.1);
        assert!(est.is_sustainable);
    }

    #[test]
    fn dual_pool_bottleneck_and_post_refresh_deduction() {
        let now_ms: i64 = 1_797_300_000_000;
        let reset_5h = iso_ms(now_ms + 4 * HOUR_MS);
        let reset_wk = iso_ms(now_ms + 6 * 24 * HOUR_MS);
        let updated_sec = (now_ms - 20 * 60_000) / 1000;

        let mut acc = Account::new("active-pro@example.com");
        acc.id = "acc-active".to_string();
        acc.quota = Some(QuotaData {
            quota_summary_groups: Some(vec![
                QuotaSummaryGroup {
                    id: "gemini".to_string(),
                    name: "Gemini".to_string(),
                    models: vec![],
                    windows: vec![
                        QuotaSummaryWindow::new("gemini:5h", "5h", 100, &reset_5h, None),
                        QuotaSummaryWindow::new("gemini:weekly", "weekly", 100, &reset_wk, None),
                    ],
                },
                QuotaSummaryGroup {
                    id: "claude".to_string(),
                    name: "Claude".to_string(),
                    models: vec![],
                    windows: vec![
                        QuotaSummaryWindow::new("claude:5h", "5h", 25, &reset_5h, None),
                        QuotaSummaryWindow::new("claude:weekly", "weekly", 100, &reset_wk, None),
                    ],
                },
            ]),
            subscription_tier: Some("g1-pro-tier".to_string()),
            quota_summary_updated_at: Some(updated_sec),
            last_updated: updated_sec,
            ..QuotaData::default()
        });

        let calls = vec![
            make_call(
                "c1",
                now_ms - 40 * 60_000,
                "gemini-4-neon",
                TokenTotals {
                    input_tokens: 100_000,
                    ..TokenTotals::default()
                },
                2.0,
            ),
            make_call(
                "c2",
                now_ms - 30 * 60_000,
                "claude-sonnet-4-6",
                TokenTotals {
                    input_tokens: 100_000,
                    ..TokenTotals::default()
                },
                2.0,
            ),
            make_call(
                "c3",
                now_ms - 10 * 60_000,
                "claude-sonnet-4-6",
                TokenTotals {
                    input_tokens: 50_000,
                    ..TokenTotals::default()
                },
                1.0,
            ),
        ];

        let est = PaidAccountRunwayEngine::estimate(
            &[acc],
            &calls,
            None,
            RunwayBurnRateWindow::Last1Hour,
            Some("acc-active"),
            now_ms,
        );
        assert_eq!(est.binding_pool, RunwayQuotaPool::Claude);
        assert!((est.pending_local_deduction_usd - 1.0).abs() < 0.01);
        assert!((est.total_immediate_available_usd - 2.0).abs() < 0.01);
        assert!((est.stock_runway_hours.unwrap_or(0.0) - (2.0 / 3.0)).abs() < 0.02);

        // Verify camelCase JSON IPC serialization
        let json = serde_json::to_string(&est).unwrap();
        assert!(json.contains("\"bindingPool\":\"claude\""));
        assert!(json.contains("\"requestedWindow\":\"1h\""));
        assert!(json.contains("\"capacitySource\":\"priorEstimate\""));
    }
}
