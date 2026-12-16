use chrono::Utc;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub thinking_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl TokenTotals {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .wrapping_add(self.output_tokens)
            .wrapping_add(self.thinking_tokens)
            .wrapping_add(self.cache_read_tokens)
            .wrapping_add(self.cache_write_tokens)
    }

    pub fn add(&mut self, other: &TokenTotals) {
        self.input_tokens = self.input_tokens.wrapping_add(other.input_tokens);
        self.output_tokens = self.output_tokens.wrapping_add(other.output_tokens);
        self.thinking_tokens = self.thinking_tokens.wrapping_add(other.thinking_tokens);
        self.cache_read_tokens = self.cache_read_tokens.wrapping_add(other.cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.wrapping_add(other.cache_write_tokens);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageBreakdown {
    pub model_id: String,
    #[serde(default)]
    pub exact: TokenTotals,
    #[serde(default)]
    pub estimated_output_tokens: u64,
    #[serde(default)]
    pub turn_count: i64,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub cache_savings_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUsageRecord {
    pub step_index: i64,
    pub timestamp_ms: i64,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<TokenTotals>,
    #[serde(default)]
    pub estimated_output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming_duration_seconds: Option<f64>,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub cache_savings_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

impl TurnUsageRecord {
    pub fn id(&self) -> String {
        format!("{}-{}", self.step_index, self.timestamp_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ConversationSessionType {
    #[default]
    Main,
    Subagent,
    Other,
}

impl ConversationSessionType {
    pub const ALL: &'static [Self] = &[Self::Main, Self::Subagent, Self::Other];

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Main => "主会话",
            Self::Subagent => "Subagent",
            Self::Other => "其他",
        }
    }

    pub fn call_source_label(&self) -> &'static str {
        match self {
            Self::Main => "主会话调用",
            Self::Subagent => "子代理调用",
            Self::Other => "其他调用",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCallRecord {
    pub id: String,
    pub conversation_id: String,
    pub conversation_title: String,
    #[serde(default)]
    pub session_type: ConversationSessionType,
    #[serde(default = "default_desktop_source")]
    pub source_kind: String,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default)]
    pub workspace_path: String,
    pub step_index: i64,
    pub timestamp_ms: i64,
    pub model_id: String,
    #[serde(default)]
    pub exact: TokenTotals,
    #[serde(default)]
    pub estimated_output_tokens: u64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub cache_savings_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_seconds: Option<f64>,
}

impl TokenCallRecord {
    pub fn cache_tokens(&self) -> u64 {
        self.exact
            .cache_read_tokens
            .wrapping_add(self.exact.cache_write_tokens)
    }

    pub fn cache_hit_rate(&self) -> f64 {
        let denom = self
            .exact
            .input_tokens
            .wrapping_add(self.exact.cache_read_tokens);
        if denom == 0 {
            return 0.0;
        }
        self.exact.cache_read_tokens as f64 / denom as f64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationUsageSummary {
    pub id: String,
    pub title: String,
    /// `"desktop"` | `"cli"`
    #[serde(default = "default_desktop_source")]
    pub source_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_uri: Option<String>,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default)]
    pub workspace_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_conversation_id: Option<String>,
    #[serde(default)]
    pub is_swarm_worker: bool,
    #[serde(default)]
    pub session_type: ConversationSessionType,
    #[serde(default)]
    pub step_count: i64,
    #[serde(default)]
    pub call_count: i64,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub last_modified_ms: i64,
    #[serde(default)]
    pub exact: TokenTotals,
    #[serde(default)]
    pub estimated_output_tokens: u64,
    #[serde(default)]
    pub total_cost_usd: f64,
    #[serde(default)]
    pub cache_savings_usd: f64,
    #[serde(default = "default_unknown_model")]
    pub primary_model_id: String,
    #[serde(default)]
    pub models_used: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributed_account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolUsageCount {
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationAuditDetail {
    pub conversation_id: String,
    #[serde(default)]
    pub turns: Vec<TurnUsageRecord>,
    #[serde(default)]
    pub peak_context_tokens: u64,
    #[serde(default)]
    pub context_window_limit: u64,
    #[serde(default)]
    pub compaction_step_indices: Vec<i64>,
    #[serde(default)]
    pub top_tools: Vec<ToolUsageCount>,
    #[serde(default)]
    pub active_files: Vec<String>,
    #[serde(default)]
    pub child_conversation_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsageSnapshot {
    pub scanned_at_ms: i64,
    pub scan_duration_ms: i64,
    pub scanned_roots: Vec<String>,
    pub conversations: Vec<ConversationUsageSummary>,
    pub calls: Vec<TokenCallRecord>,
    pub by_model: Vec<ModelUsageBreakdown>,
    pub exact_totals: TokenTotals,
    pub estimated_output_tokens: u64,
    pub total_cost_usd: f64,
    pub total_cache_savings_usd: f64,
}

impl Default for TokenUsageSnapshot {
    fn default() -> Self {
        Self {
            scanned_at_ms: Utc::now().timestamp_millis(),
            scan_duration_ms: 0,
            scanned_roots: Vec::new(),
            conversations: Vec::new(),
            calls: Vec::new(),
            by_model: Vec::new(),
            exact_totals: TokenTotals::default(),
            estimated_output_tokens: 0,
            total_cost_usd: 0.0,
            total_cache_savings_usd: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributionSpan {
    pub account_id: String,
    pub email: String,
    pub pid: i32,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkModelCapacity {
    pub model_id: String,
    pub display_name: String,
    pub blended_usd_per_million: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_weekly_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_five_hour_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_tokens: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenMix {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

impl Default for TokenMix {
    fn default() -> Self {
        Self {
            input: 0.09,
            output: 0.01,
            cache_read: 0.90,
            cache_write: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCalibrationResult {
    /// `"attributed"` | `"local_pool"`
    pub attribution_mode: String,
    pub cross_account_contaminated: bool,
    /// `"high"` | `"medium"` | `"low"`
    pub confidence: String,
    pub weekly_drop: f64,
    pub five_hour_drop: f64,
    pub gemini_cost_usd: f64,
    pub third_party_cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_weekly_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_five_hour_usd: Option<f64>,
    pub mix_is_observed: bool,
    pub token_mix: TokenMix,
    #[serde(default)]
    pub benchmarks: Vec<BenchmarkModelCapacity>,
    #[serde(default)]
    pub calibration_span_hours: f64,
    #[serde(default)]
    pub third_party_weekly_drop: f64,
    #[serde(default)]
    pub third_party_five_hour_drop: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_third_party_weekly_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_third_party_five_hour_usd: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ForecastCoverageStatus {
    Covered,
    Gap,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastAccountContribution {
    pub account_id: String,
    pub email: String,
    pub tokens_provided: f64,
    #[serde(default)]
    pub reset_events_ms: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastSlot {
    pub label: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub demand_tokens: f64,
    pub covered_tokens: f64,
    pub status: ForecastCoverageStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastDay {
    pub day_offset: i32,
    pub day_start_ms: i64,
    pub day_end_ms: i64,
    pub status: ForecastCoverageStatus,
    pub demand_tokens: f64,
    pub covered_tokens: f64,
    #[serde(default)]
    pub reset_timestamps_ms: Vec<i64>,
    #[serde(default)]
    pub contributions: Vec<ForecastAccountContribution>,
    #[serde(default)]
    pub today_slots: Vec<ForecastSlot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProQuotaForecastResult {
    pub generated_at_ms: i64,
    pub next_refresh_at_ms: i64,
    pub daily_demand_tokens: f64,
    pub estimated_weekly_pool_tokens: f64,
    pub estimated_short_pool_tokens: f64,
    pub eligible_account_count: i32,
    #[serde(default)]
    pub days: Vec<ForecastDay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

fn default_desktop_source() -> String {
    "desktop".to_string()
}

fn default_unknown_model() -> String {
    "unknown".to_string()
}
