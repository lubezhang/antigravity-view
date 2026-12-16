//! Fast backend aggregation, filtering, 365-day heatmap generation, and pagination for
//! `TokenUsageSnapshot` (ports `TokenUsageAnalytics.swift` for Tauri IPC performance).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, DateTime, Duration, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use antigravity_core::domain::TokenPricing;
use antigravity_core::models::{
    ConversationSessionType, ConversationUsageSummary, TokenCallRecord, TokenUsageSnapshot,
};

static REVISION_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_revision() -> u64 {
    REVISION_COUNTER.fetch_add(1, Ordering::Relaxed)
}

// MARK: - Filter & Query Models

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TokenTimeRange {
    #[serde(rename = "all")]
    All,
    #[default]
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "7d")]
    Last7Days,
    #[serde(rename = "30d")]
    Last30Days,
    #[serde(rename = "90d")]
    Last90Days,
    #[serde(rename = "365d")]
    Last365Days,
}

impl TokenTimeRange {
    pub fn label(&self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Today => "今天",
            Self::Last7Days => "近 7 天",
            Self::Last30Days => "近 30 天",
            Self::Last90Days => "近 90 天",
            Self::Last365Days => "近 365 天",
        }
    }

    pub fn start_timestamp_ms(&self, now_ms: i64) -> Option<i64> {
        let today = local_date_for_ms(now_ms);
        let offset_days = match self {
            Self::All => return None,
            Self::Today => 0,
            Self::Last7Days => -6,
            Self::Last30Days => -29,
            Self::Last90Days => -89,
            Self::Last365Days => -364,
        };
        let target_date = today + Duration::days(offset_days);
        Some(local_midnight_ms(target_date))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TokenSessionTypeFilter {
    #[default]
    All,
    Main,
    Subagent,
    Other,
}

impl TokenSessionTypeFilter {
    pub fn matches(&self, session_type: ConversationSessionType) -> bool {
        match self {
            Self::All => true,
            Self::Main => session_type == ConversationSessionType::Main,
            Self::Subagent => session_type == ConversationSessionType::Subagent,
            Self::Other => session_type == ConversationSessionType::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TokenTrendMetric {
    #[default]
    Total,
    Input,
    Thinking,
    Output,
    Cache,
    Calls,
    CacheHitRate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsageFilterState {
    pub time_range: TokenTimeRange,
    pub session_type: TokenSessionTypeFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub include_cache: bool,
    pub search_text: String,
}

impl Default for TokenUsageFilterState {
    fn default() -> Self {
        Self {
            time_range: TokenTimeRange::Today,
            session_type: TokenSessionTypeFilter::All,
            model_id: None,
            workspace_name: None,
            include_cache: true,
            search_text: String::new(),
        }
    }
}

impl TokenUsageFilterState {
    pub fn is_default(&self) -> bool {
        self.time_range == TokenTimeRange::Today
            && self.session_type == TokenSessionTypeFilter::All
            && self.model_id.is_none()
            && self.workspace_name.is_none()
            && self.include_cache
            && self.search_text.trim().is_empty()
    }
}

/// Paginated query input for Tauri frontend commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsageQuery {
    pub filter: TokenUsageFilterState,
    pub calls_page: usize,
    pub calls_page_size: usize,
    pub models_page: usize,
    pub models_page_size: usize,
    pub workspaces_page: usize,
    pub workspaces_page_size: usize,
    pub conversations_page: usize,
    pub conversations_page_size: usize,
}

impl Default for TokenUsageQuery {
    fn default() -> Self {
        Self {
            filter: TokenUsageFilterState::default(),
            calls_page: 1,
            calls_page_size: 20,
            models_page: 1,
            models_page_size: 8,
            workspaces_page: 1,
            workspaces_page_size: 8,
            conversations_page: 1,
            conversations_page_size: 25,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSlice<T> {
    pub items: Vec<T>,
    pub page: usize,
    pub page_size: usize,
    pub total_items: usize,
    pub total_pages: usize,
}

impl<T> PageSlice<T> {
    pub fn paginate(all: Vec<T>, requested_page: usize, requested_size: usize) -> Self {
        let page_size = requested_size.max(1);
        let total_items = all.len();
        let total_pages = if total_items == 0 {
            1
        } else {
            total_items.div_ceil(page_size)
        };
        let page = requested_page.clamp(1, total_pages);
        let start = (page - 1) * page_size;
        let items = all.into_iter().skip(start).take(page_size).collect();
        Self {
            items,
            page,
            page_size,
            total_items,
            total_pages,
        }
    }
}

// MARK: - Aggregated Report Models

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTrendPoint {
    /// `yyyy-MM-dd`
    pub id: String,
    pub date_ms: i64,
    /// `MM-dd`
    pub short_date_label: String,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub cache_read_tokens: u64,
    pub call_count: i64,
    pub cache_hit_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatmapDayCell {
    /// `yyyy-MM-dd`
    pub id: String,
    pub date_ms: i64,
    /// `0..=52`
    pub week_index: i32,
    /// `0 = Mon ... 6 = Sun`
    pub weekday_index: i32,
    pub total_tokens: u64,
    pub call_count: i64,
    /// `0..=4`
    pub level: i32,
    pub is_today: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDistributionRow {
    pub model_id: String,
    pub display_name: String,
    pub provider_name: String,
    pub call_count: i64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDistributionRow {
    pub workspace_name: String,
    pub workspace_path: String,
    pub conversation_count: i64,
    pub call_count: i64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTypeDistributionRow {
    pub session_type: ConversationSessionType,
    pub conversation_count: i64,
    pub call_count: i64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub total_tokens: u64,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDetailRow {
    pub id: String,
    pub title: String,
    pub session_type: ConversationSessionType,
    pub source_kind: String,
    pub workspace_name: String,
    pub workspace_path: String,
    pub primary_model_id: String,
    pub primary_model_display_name: String,
    pub last_modified_ms: i64,
    pub call_count: i64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub is_empty_calls: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageReport {
    pub revision: u64,
    pub total_tokens: u64,
    pub all_exact_total_tokens: u64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_tokens: u64,
    pub non_cache_tokens: u64,
    pub estimated_output_tokens: u64,
    pub conversation_count: i64,
    pub call_count: i64,
    pub avg_tokens_per_call: u64,
    pub cache_hit_rate: f64,
    pub total_cost_usd: f64,
    pub cache_savings_usd: f64,

    pub daily_trend: Vec<DailyTrendPoint>,
    pub filtered_calls: Vec<TokenCallRecord>,
    pub heatmap_365: Vec<HeatmapDayCell>,
    pub heatmap_start_date: String,
    pub heatmap_end_date: String,
    pub model_rows: Vec<ModelDistributionRow>,
    pub workspace_rows: Vec<WorkspaceDistributionRow>,
    pub session_type_rows: Vec<SessionTypeDistributionRow>,
    pub conversation_rows: Vec<ConversationDetailRow>,

    pub available_models: Vec<String>,
    pub available_workspaces: Vec<String>,
}

/// IPC-friendly paginated variant of [`TokenUsageReport`] for fast Tauri frontend rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedTokenUsageReport {
    pub revision: u64,
    pub total_tokens: u64,
    pub all_exact_total_tokens: u64,
    pub input_tokens: u64,
    pub thinking_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_tokens: u64,
    pub non_cache_tokens: u64,
    pub estimated_output_tokens: u64,
    pub conversation_count: i64,
    pub call_count: i64,
    pub avg_tokens_per_call: u64,
    pub cache_hit_rate: f64,
    pub total_cost_usd: f64,
    pub cache_savings_usd: f64,

    pub daily_trend: Vec<DailyTrendPoint>,
    pub heatmap_365: Vec<HeatmapDayCell>,
    pub heatmap_start_date: String,
    pub heatmap_end_date: String,
    pub session_type_rows: Vec<SessionTypeDistributionRow>,

    pub calls_page: PageSlice<TokenCallRecord>,
    pub models_page: PageSlice<ModelDistributionRow>,
    pub workspaces_page: PageSlice<WorkspaceDistributionRow>,
    pub conversations_page: PageSlice<ConversationDetailRow>,

    pub available_models: Vec<String>,
    pub available_workspaces: Vec<String>,
}

// MARK: - Analytics Engine

pub struct TokenUsageAnalytics;

impl TokenUsageAnalytics {
    /// Build a full aggregated report for `snapshot` and `filter` at the current timestamp.
    pub fn build_report_now(
        snapshot: &TokenUsageSnapshot,
        filter: &TokenUsageFilterState,
    ) -> TokenUsageReport {
        Self::build_report(snapshot, filter, Utc::now().timestamp_millis())
    }

    /// Build a paginated report ready for direct Tauri IPC serialization.
    pub fn query_report_now(
        snapshot: &TokenUsageSnapshot,
        query: &TokenUsageQuery,
    ) -> PaginatedTokenUsageReport {
        Self::query_report(snapshot, query, Utc::now().timestamp_millis())
    }

    pub fn query_report(
        snapshot: &TokenUsageSnapshot,
        query: &TokenUsageQuery,
        now_ms: i64,
    ) -> PaginatedTokenUsageReport {
        let full = Self::build_report(snapshot, &query.filter, now_ms);
        PaginatedTokenUsageReport {
            revision: full.revision,
            total_tokens: full.total_tokens,
            all_exact_total_tokens: full.all_exact_total_tokens,
            input_tokens: full.input_tokens,
            thinking_tokens: full.thinking_tokens,
            output_tokens: full.output_tokens,
            cache_read_tokens: full.cache_read_tokens,
            cache_write_tokens: full.cache_write_tokens,
            cache_tokens: full.cache_tokens,
            non_cache_tokens: full.non_cache_tokens,
            estimated_output_tokens: full.estimated_output_tokens,
            conversation_count: full.conversation_count,
            call_count: full.call_count,
            avg_tokens_per_call: full.avg_tokens_per_call,
            cache_hit_rate: full.cache_hit_rate,
            total_cost_usd: full.total_cost_usd,
            cache_savings_usd: full.cache_savings_usd,
            daily_trend: full.daily_trend,
            heatmap_365: full.heatmap_365,
            heatmap_start_date: full.heatmap_start_date,
            heatmap_end_date: full.heatmap_end_date,
            session_type_rows: full.session_type_rows,
            calls_page: PageSlice::paginate(
                full.filtered_calls,
                query.calls_page,
                query.calls_page_size,
            ),
            models_page: PageSlice::paginate(
                full.model_rows,
                query.models_page,
                query.models_page_size,
            ),
            workspaces_page: PageSlice::paginate(
                full.workspace_rows,
                query.workspaces_page,
                query.workspaces_page_size,
            ),
            conversations_page: PageSlice::paginate(
                full.conversation_rows,
                query.conversations_page,
                query.conversations_page_size,
            ),
            available_models: full.available_models,
            available_workspaces: full.available_workspaces,
        }
    }

    pub fn build_report(
        snapshot: &TokenUsageSnapshot,
        filter: &TokenUsageFilterState,
        now_ms: i64,
    ) -> TokenUsageReport {
        let today = local_date_for_ms(now_ms);
        let today_start_ms = local_midnight_ms(today);
        let start_ms = filter.time_range.start_timestamp_ms(now_ms);
        let query = filter.search_text.trim().to_lowercase();

        // Available filter options from full snapshot
        let mut model_set: HashSet<String> = HashSet::new();
        let mut ws_set: HashSet<String> = HashSet::new();
        for c in &snapshot.calls {
            if !c.model_id.is_empty() {
                model_set.insert(c.model_id.clone());
            }
            if !c.workspace_name.is_empty() {
                ws_set.insert(c.workspace_name.clone());
            }
        }
        for conv in &snapshot.conversations {
            if !conv.primary_model_id.is_empty() && conv.primary_model_id != "unknown" {
                model_set.insert(conv.primary_model_id.clone());
            }
            ws_set.insert(non_empty_ws(&conv.workspace_name).to_string());
        }

        let mut available_models: Vec<String> = model_set.into_iter().collect();
        available_models.sort_by(|a, b| {
            TokenPricing::display_name(a)
                .to_lowercase()
                .cmp(&TokenPricing::display_name(b).to_lowercase())
        });

        let mut available_workspaces: Vec<String> = ws_set.into_iter().collect();
        available_workspaces.sort_by(|a, b| {
            if a == "未关联工作区" && b != "未关联工作区" {
                std::cmp::Ordering::Greater
            } else if b == "未关联工作区" && a != "未关联工作区" {
                std::cmp::Ordering::Less
            } else {
                a.to_lowercase().cmp(&b.to_lowercase())
            }
        });

        let matches_search =
            |title: &str, ws_name: &str, ws_path: &str, model_id: &str, conv_id: &str| -> bool {
                if query.is_empty() {
                    return true;
                }
                let display = TokenPricing::display_name(model_id).to_lowercase();
                title.to_lowercase().contains(&query)
                    || ws_name.to_lowercase().contains(&query)
                    || ws_path.to_lowercase().contains(&query)
                    || model_id.to_lowercase().contains(&query)
                    || display.contains(&query)
                    || conv_id.to_lowercase().contains(&query)
            };

        // 1. Filter calls
        let filtered_calls: Vec<TokenCallRecord> = snapshot
            .calls
            .iter()
            .filter(|call| {
                if let Some(s) = start_ms {
                    if call.timestamp_ms > 0 && call.timestamp_ms < s {
                        return false;
                    }
                }
                if !filter.session_type.matches(call.session_type) {
                    return false;
                }
                if let Some(m) = filter.model_id.as_deref() {
                    if call.model_id != m {
                        return false;
                    }
                }
                let ws = non_empty_ws(&call.workspace_name);
                if let Some(target_ws) = filter.workspace_name.as_deref() {
                    if ws != target_ws {
                        return false;
                    }
                }
                matches_search(
                    &call.conversation_title,
                    ws,
                    &call.workspace_path,
                    &call.model_id,
                    &call.conversation_id,
                )
            })
            .cloned()
            .collect();

        // 2. Group filtered calls by conversation_id
        let mut calls_by_conv: HashMap<&str, Vec<&TokenCallRecord>> = HashMap::new();
        for call in &filtered_calls {
            calls_by_conv
                .entry(call.conversation_id.as_str())
                .or_default()
                .push(call);
        }

        // 3. Filter conversations (retain matching 0-call conversations in scope)
        let matching_conversations: Vec<&ConversationUsageSummary> = snapshot
            .conversations
            .iter()
            .filter(|conv| {
                if calls_by_conv
                    .get(conv.id.as_str())
                    .is_some_and(|v| !v.is_empty())
                {
                    return true;
                }
                if let Some(s) = start_ms {
                    if conv.last_modified_ms > 0 && conv.last_modified_ms < s {
                        return false;
                    }
                }
                if !filter.session_type.matches(conv.session_type) {
                    return false;
                }
                if let Some(m) = filter.model_id.as_deref() {
                    if conv.primary_model_id != m && !conv.models_used.iter().any(|x| x == m) {
                        return false;
                    }
                }
                let ws = non_empty_ws(&conv.workspace_name);
                if let Some(target_ws) = filter.workspace_name.as_deref() {
                    if ws != target_ws {
                        return false;
                    }
                }
                matches_search(
                    &conv.title,
                    ws,
                    &conv.workspace_path,
                    &conv.primary_model_id,
                    &conv.id,
                )
            })
            .collect();

        // 4. Grand totals & dimensional accumulators
        let mut input_tok: u64 = 0;
        let mut think_tok: u64 = 0;
        let mut output_tok: u64 = 0;
        let mut cache_read_tok: u64 = 0;
        let mut cache_write_tok: u64 = 0;
        let mut est_out_tok: u64 = 0;
        let mut cost_usd = 0.0;
        let mut savings_usd = 0.0;

        #[derive(Default)]
        struct ModelAcc {
            calls: i64,
            input: u64,
            thinking: u64,
            output: u64,
            cache: u64,
            cost: f64,
        }
        #[derive(Default)]
        struct WsAcc {
            path: String,
            conv_ids: HashSet<String>,
            calls: i64,
            input: u64,
            thinking: u64,
            output: u64,
            cache: u64,
        }
        #[derive(Default)]
        struct DayAcc {
            input: u64,
            thinking: u64,
            output: u64,
            cache: u64,
            cache_read: u64,
            calls: i64,
        }
        #[derive(Default)]
        struct TypeAcc {
            conv_ids: HashSet<String>,
            calls: i64,
            input: u64,
            thinking: u64,
            output: u64,
            cache: u64,
        }

        let mut model_map: HashMap<String, ModelAcc> = HashMap::new();
        let mut ws_map: HashMap<String, WsAcc> = HashMap::new();
        let mut day_map: HashMap<i64, DayAcc> = HashMap::new();
        let mut type_map: HashMap<ConversationSessionType, TypeAcc> = HashMap::from([
            (ConversationSessionType::Main, TypeAcc::default()),
            (ConversationSessionType::Subagent, TypeAcc::default()),
            (ConversationSessionType::Other, TypeAcc::default()),
        ]);

        let day_offset = |ts_ms: i64| -> i64 {
            let d = local_date_for_ms(ts_ms);
            (d - today).num_days()
        };

        // Seed conversation presence into workspace & sessionType maps (so 0-call convs count)
        for conv in &matching_conversations {
            let ws_name = non_empty_ws(&conv.workspace_name).to_string();
            let w = ws_map.entry(ws_name).or_default();
            if w.path.is_empty() && !conv.workspace_path.is_empty() {
                w.path = conv.workspace_path.clone();
            }
            w.conv_ids.insert(conv.id.clone());

            type_map
                .entry(conv.session_type)
                .or_default()
                .conv_ids
                .insert(conv.id.clone());
        }

        for call in &filtered_calls {
            let c_cache = call.cache_tokens();
            input_tok = input_tok.wrapping_add(call.exact.input_tokens);
            think_tok = think_tok.wrapping_add(call.exact.thinking_tokens);
            output_tok = output_tok.wrapping_add(call.exact.output_tokens);
            cache_read_tok = cache_read_tok.wrapping_add(call.exact.cache_read_tokens);
            cache_write_tok = cache_write_tok.wrapping_add(call.exact.cache_write_tokens);
            est_out_tok = est_out_tok.wrapping_add(call.estimated_output_tokens);
            cost_usd += call.cost_usd;
            savings_usd += call.cache_savings_usd;

            let m = model_map.entry(call.model_id.clone()).or_default();
            m.calls += 1;
            m.input = m.input.wrapping_add(call.exact.input_tokens);
            m.thinking = m.thinking.wrapping_add(call.exact.thinking_tokens);
            m.output = m.output.wrapping_add(call.exact.output_tokens);
            m.cache = m.cache.wrapping_add(c_cache);
            m.cost += call.cost_usd;

            let ws_name = non_empty_ws(&call.workspace_name).to_string();
            let w = ws_map.entry(ws_name).or_default();
            if w.path.is_empty() && !call.workspace_path.is_empty() {
                w.path = call.workspace_path.clone();
            }
            w.conv_ids.insert(call.conversation_id.clone());
            w.calls += 1;
            w.input = w.input.wrapping_add(call.exact.input_tokens);
            w.thinking = w.thinking.wrapping_add(call.exact.thinking_tokens);
            w.output = w.output.wrapping_add(call.exact.output_tokens);
            w.cache = w.cache.wrapping_add(c_cache);

            let st = type_map.entry(call.session_type).or_default();
            st.conv_ids.insert(call.conversation_id.clone());
            st.calls += 1;
            st.input = st.input.wrapping_add(call.exact.input_tokens);
            st.thinking = st.thinking.wrapping_add(call.exact.thinking_tokens);
            st.output = st.output.wrapping_add(call.exact.output_tokens);
            st.cache = st.cache.wrapping_add(c_cache);

            if call.timestamp_ms > 0 {
                let offset = day_offset(call.timestamp_ms);
                let da = day_map.entry(offset).or_default();
                da.input = da.input.wrapping_add(call.exact.input_tokens);
                da.thinking = da.thinking.wrapping_add(call.exact.thinking_tokens);
                da.output = da.output.wrapping_add(call.exact.output_tokens);
                da.cache = da.cache.wrapping_add(c_cache);
                da.cache_read = da.cache_read.wrapping_add(call.exact.cache_read_tokens);
                da.calls += 1;
            }
        }

        let cache_tok = cache_read_tok.wrapping_add(cache_write_tok);
        let non_cache_tok = input_tok.wrapping_add(think_tok).wrapping_add(output_tok);
        let all_exact_total = non_cache_tok.wrapping_add(cache_tok);
        let effective_total = if filter.include_cache {
            all_exact_total
        } else {
            non_cache_tok
        };
        let call_count = filtered_calls.len() as i64;
        let avg_per_call = if call_count > 0 {
            effective_total / (call_count as u64)
        } else {
            0
        };
        let hit_denom = input_tok.wrapping_add(cache_read_tok);
        let cache_hit_rate = if hit_denom > 0 {
            cache_read_tok as f64 / hit_denom as f64
        } else {
            0.0
        };

        // 5. Continuous daily trend points
        let max_days_to_plot: i64 = match filter.time_range {
            TokenTimeRange::Today => 1,
            TokenTimeRange::Last7Days => 7,
            TokenTimeRange::Last30Days => 30,
            TokenTimeRange::Last90Days => 90,
            TokenTimeRange::Last365Days => 365,
            TokenTimeRange::All => {
                if let Some(&earliest_offset) = day_map.keys().min() {
                    let span = (1 - earliest_offset).max(1);
                    (span + 2).clamp(12, 60)
                } else {
                    12
                }
            }
        };

        let mut daily_trend = Vec::with_capacity(max_days_to_plot as usize);
        for offset in -(max_days_to_plot - 1)..=0 {
            let d = today + Duration::days(offset);
            let date_ms = local_midnight_ms(d);
            let id = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
            let short_date_label = format!("{:02}-{:02}", d.month(), d.day());
            if let Some(acc) = day_map.get(&offset) {
                let total = acc
                    .input
                    .wrapping_add(acc.thinking)
                    .wrapping_add(acc.output)
                    .wrapping_add(acc.cache);
                let denom = acc.input.wrapping_add(acc.cache_read);
                let hr = if denom > 0 {
                    acc.cache_read as f64 / denom as f64
                } else {
                    0.0
                };
                daily_trend.push(DailyTrendPoint {
                    id,
                    date_ms,
                    short_date_label,
                    total_tokens: total,
                    input_tokens: acc.input,
                    thinking_tokens: acc.thinking,
                    output_tokens: acc.output,
                    cache_tokens: acc.cache,
                    cache_read_tokens: acc.cache_read,
                    call_count: acc.calls,
                    cache_hit_rate: hr,
                });
            } else {
                daily_trend.push(DailyTrendPoint {
                    id,
                    date_ms,
                    short_date_label,
                    total_tokens: 0,
                    input_tokens: 0,
                    thinking_tokens: 0,
                    output_tokens: 0,
                    cache_tokens: 0,
                    cache_read_tokens: 0,
                    call_count: 0,
                    cache_hit_rate: 0.0,
                });
            }
        }

        // 6. 365-day heatmap (always reflects non-time-range filters across past 365 days)
        let heatmap_start_date = today - Duration::days(364);
        let heatmap_start_ms = local_midnight_ms(heatmap_start_date);
        let mut hm_by_offset: HashMap<i64, (u64, i64)> = HashMap::new();

        for call in &snapshot.calls {
            if call.timestamp_ms < heatmap_start_ms {
                continue;
            }
            if !filter.session_type.matches(call.session_type) {
                continue;
            }
            if let Some(m) = filter.model_id.as_deref() {
                if call.model_id != m {
                    continue;
                }
            }
            let ws = non_empty_ws(&call.workspace_name);
            if let Some(target_ws) = filter.workspace_name.as_deref() {
                if ws != target_ws {
                    continue;
                }
            }
            if !matches_search(
                &call.conversation_title,
                ws,
                &call.workspace_path,
                &call.model_id,
                &call.conversation_id,
            ) {
                continue;
            }

            let offset = day_offset(call.timestamp_ms);
            let tok = if filter.include_cache {
                call.exact.total_tokens()
            } else {
                call.exact
                    .input_tokens
                    .wrapping_add(call.exact.thinking_tokens)
                    .wrapping_add(call.exact.output_tokens)
            };
            let entry = hm_by_offset.entry(offset).or_insert((0, 0));
            entry.0 = entry.0.wrapping_add(tok);
            entry.1 += 1;
        }

        let max_day_tok = hm_by_offset.values().map(|v| v.0).max().unwrap_or(0);
        let start_offset_from_monday = heatmap_start_date.weekday().num_days_from_monday() as i64;
        let grid_origin_offset = -(364 + start_offset_from_monday);
        let total_span_days = (-grid_origin_offset + 1) as usize;
        let mut heatmap_365 = Vec::with_capacity(total_span_days);

        for i in 0..total_span_days {
            let offset = grid_origin_offset + i as i64;
            let d = today + Duration::days(offset);
            let date_ms = local_midnight_ms(d);
            let id = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
            let (tokens, calls) = hm_by_offset.get(&offset).copied().unwrap_or((0, 0));
            let level = if tokens == 0 || max_day_tok == 0 {
                0
            } else {
                let ratio = tokens as f64 / max_day_tok as f64;
                if ratio >= 0.72 {
                    4
                } else if ratio >= 0.40 {
                    3
                } else if ratio >= 0.14 {
                    2
                } else {
                    1
                }
            };
            heatmap_365.push(HeatmapDayCell {
                id,
                date_ms,
                week_index: (i / 7) as i32,
                weekday_index: (i % 7) as i32,
                total_tokens: tokens,
                call_count: calls,
                level,
                is_today: offset == 0,
            });
        }

        // 7. Model distribution rows
        let mut model_rows: Vec<ModelDistributionRow> = model_map
            .into_iter()
            .map(|(mid, acc)| {
                let non_cache = acc
                    .input
                    .wrapping_add(acc.thinking)
                    .wrapping_add(acc.output);
                let total = if filter.include_cache {
                    non_cache.wrapping_add(acc.cache)
                } else {
                    non_cache
                };
                let share = if effective_total > 0 {
                    total as f64 / effective_total as f64
                } else {
                    0.0
                };
                ModelDistributionRow {
                    display_name: TokenPricing::display_name(&mid),
                    provider_name: TokenPricing::provider_name(&mid).to_string(),
                    model_id: mid,
                    call_count: acc.calls,
                    input_tokens: acc.input,
                    thinking_tokens: acc.thinking,
                    output_tokens: acc.output,
                    cache_tokens: acc.cache,
                    total_tokens: total,
                    cost_usd: acc.cost,
                    share,
                }
            })
            .collect();
        model_rows.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.call_count.cmp(&a.call_count))
                .then_with(|| a.model_id.cmp(&b.model_id))
        });

        // 8. Workspace distribution rows
        let mut workspace_rows: Vec<WorkspaceDistributionRow> = ws_map
            .into_iter()
            .map(|(ws_name, acc)| {
                let non_cache = acc
                    .input
                    .wrapping_add(acc.thinking)
                    .wrapping_add(acc.output);
                let total = if filter.include_cache {
                    non_cache.wrapping_add(acc.cache)
                } else {
                    non_cache
                };
                WorkspaceDistributionRow {
                    workspace_name: ws_name,
                    workspace_path: acc.path,
                    conversation_count: acc.conv_ids.len() as i64,
                    call_count: acc.calls,
                    input_tokens: acc.input,
                    thinking_tokens: acc.thinking,
                    output_tokens: acc.output,
                    cache_tokens: acc.cache,
                    total_tokens: total,
                }
            })
            .collect();
        workspace_rows.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.conversation_count.cmp(&a.conversation_count))
                .then_with(|| {
                    a.workspace_name
                        .to_lowercase()
                        .cmp(&b.workspace_name.to_lowercase())
                })
        });

        // 9. Session type distribution rows (fixed order: Main, Subagent, Other)
        let session_type_rows: Vec<SessionTypeDistributionRow> = ConversationSessionType::ALL
            .iter()
            .map(|&st| {
                let acc = type_map.get(&st);
                let input = acc.map_or(0, |a| a.input);
                let thinking = acc.map_or(0, |a| a.thinking);
                let output = acc.map_or(0, |a| a.output);
                let cache = acc.map_or(0, |a| a.cache);
                let non_cache = input.wrapping_add(thinking).wrapping_add(output);
                let total = if filter.include_cache {
                    non_cache.wrapping_add(cache)
                } else {
                    non_cache
                };
                let share = if effective_total > 0 {
                    total as f64 / effective_total as f64
                } else {
                    0.0
                };
                SessionTypeDistributionRow {
                    session_type: st,
                    conversation_count: acc.map_or(0, |a| a.conv_ids.len() as i64),
                    call_count: acc.map_or(0, |a| a.calls),
                    input_tokens: input,
                    thinking_tokens: thinking,
                    output_tokens: output,
                    cache_tokens: cache,
                    total_tokens: total,
                    share,
                }
            })
            .collect();

        // 10. Conversation detail rows
        let mut conversation_rows: Vec<ConversationDetailRow> = matching_conversations
            .iter()
            .map(|conv| {
                let conv_calls = calls_by_conv
                    .get(conv.id.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let mut c_in: u64 = 0;
                let mut c_think: u64 = 0;
                let mut c_out: u64 = 0;
                let mut c_cache: u64 = 0;
                let mut c_cost = 0.0;
                let mut per_model: HashMap<&str, u64> = HashMap::new();

                for c in conv_calls {
                    c_in = c_in.wrapping_add(c.exact.input_tokens);
                    c_think = c_think.wrapping_add(c.exact.thinking_tokens);
                    c_out = c_out.wrapping_add(c.exact.output_tokens);
                    c_cache = c_cache.wrapping_add(c.cache_tokens());
                    c_cost += c.cost_usd;
                    let entry = per_model.entry(c.model_id.as_str()).or_insert(0);
                    *entry = entry.wrapping_add(c.exact.total_tokens());
                }

                let non_cache = c_in.wrapping_add(c_think).wrapping_add(c_out);
                let total = if filter.include_cache {
                    non_cache.wrapping_add(c_cache)
                } else {
                    non_cache
                };
                let primary_model = per_model
                    .into_iter()
                    .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
                    .map(|(k, _)| k.to_string())
                    .unwrap_or_else(|| conv.primary_model_id.clone());
                let ws_name = non_empty_ws(&conv.workspace_name).to_string();

                ConversationDetailRow {
                    id: conv.id.clone(),
                    title: conv.title.clone(),
                    session_type: conv.session_type,
                    source_kind: conv.source_kind.clone(),
                    workspace_name: ws_name,
                    workspace_path: conv.workspace_path.clone(),
                    primary_model_display_name: TokenPricing::display_name(&primary_model),
                    primary_model_id: primary_model,
                    last_modified_ms: conv.last_modified_ms,
                    call_count: conv_calls.len() as i64,
                    input_tokens: c_in,
                    thinking_tokens: c_think,
                    output_tokens: c_out,
                    cache_tokens: c_cache,
                    total_tokens: total,
                    cost_usd: c_cost,
                    is_empty_calls: conv_calls.is_empty(),
                }
            })
            .collect();
        conversation_rows.sort_by(|a, b| {
            b.last_modified_ms
                .cmp(&a.last_modified_ms)
                .then_with(|| a.id.cmp(&b.id))
        });

        let heatmap_start_str = format!(
            "{:04}-{:02}-{:02}",
            heatmap_start_date.year(),
            heatmap_start_date.month(),
            heatmap_start_date.day()
        );
        let heatmap_end_str = format!("{:04}-{:02}-{:02}", today.year(), today.month(), today.day());

        let _ = today_start_ms; // kept for clarity

        TokenUsageReport {
            revision: next_revision(),
            total_tokens: effective_total,
            all_exact_total_tokens: all_exact_total,
            input_tokens: input_tok,
            thinking_tokens: think_tok,
            output_tokens: output_tok,
            cache_read_tokens: cache_read_tok,
            cache_write_tokens: cache_write_tok,
            cache_tokens: cache_tok,
            non_cache_tokens: non_cache_tok,
            estimated_output_tokens: est_out_tok,
            conversation_count: conversation_rows.len() as i64,
            call_count,
            avg_tokens_per_call: avg_per_call,
            cache_hit_rate,
            total_cost_usd: cost_usd,
            cache_savings_usd: savings_usd,
            daily_trend,
            filtered_calls,
            heatmap_365,
            heatmap_start_date: heatmap_start_str,
            heatmap_end_date: heatmap_end_str,
            model_rows,
            workspace_rows,
            session_type_rows,
            conversation_rows,
            available_models,
            available_workspaces,
        }
    }
}

fn non_empty_ws(ws: &str) -> &str {
    if ws.trim().is_empty() {
        "未关联工作区"
    } else {
        ws
    }
}

fn local_date_for_ms(ts_ms: i64) -> NaiveDate {
    DateTime::from_timestamp_millis(ts_ms)
        .map(|utc| utc.with_timezone(&Local).date_naive())
        .unwrap_or_else(|| Local::now().date_naive())
}

fn local_midnight_ms(date: NaiveDate) -> i64 {
    if let Some(naive_dt) = date.and_hms_opt(0, 0, 0) {
        if let Some(local_dt) = Local.from_local_datetime(&naive_dt).earliest() {
            return local_dt.timestamp_millis();
        }
    }
    Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
        .timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::TokenTotals;

    fn sample_snapshot(now_ms: i64) -> TokenUsageSnapshot {
        let day_ms = 24 * 3600 * 1000_i64;
        let mut calls = Vec::new();
        let mut convs = Vec::new();

        // 25 calls today on gemini-4-neon (Main) in repo-a
        for i in 0..25_i64 {
            calls.push(TokenCallRecord {
                id: format!("c1-{i}"),
                conversation_id: "c1".to_string(),
                conversation_title: "Refactor Auth Flow".to_string(),
                session_type: ConversationSessionType::Main,
                source_kind: "desktop".to_string(),
                workspace_name: "repo-a".to_string(),
                workspace_path: "/work/repo-a".to_string(),
                step_index: i,
                timestamp_ms: now_ms - i * 1000,
                model_id: "gemini-4-neon".to_string(),
                exact: TokenTotals {
                    input_tokens: 1000,
                    output_tokens: 200,
                    thinking_tokens: 100,
                    cache_read_tokens: 4000,
                    cache_write_tokens: 0,
                },
                estimated_output_tokens: 0,
                cost_usd: 0.01,
                cache_savings_usd: 0.02,
                ttft_seconds: Some(0.5),
            });
        }

        // 2 calls 10 days ago on claude-sonnet-4-6 (Subagent) in repo-b
        for i in 0..2_i64 {
            calls.push(TokenCallRecord {
                id: format!("c2-{i}"),
                conversation_id: "c2".to_string(),
                conversation_title: "Worker Lint Check".to_string(),
                session_type: ConversationSessionType::Subagent,
                source_kind: "desktop".to_string(),
                workspace_name: "repo-b".to_string(),
                workspace_path: "/work/repo-b".to_string(),
                step_index: i,
                timestamp_ms: now_ms - 10 * day_ms - i * 1000,
                model_id: "claude-sonnet-4-6".to_string(),
                exact: TokenTotals {
                    input_tokens: 500,
                    output_tokens: 100,
                    thinking_tokens: 0,
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                },
                estimated_output_tokens: 0,
                cost_usd: 0.005,
                cache_savings_usd: 0.0,
                ttft_seconds: None,
            });
        }

        convs.push(ConversationUsageSummary {
            id: "c1".to_string(),
            title: "Refactor Auth Flow".to_string(),
            source_kind: "desktop".to_string(),
            workspace_uri: None,
            workspace_name: "repo-a".to_string(),
            workspace_path: "/work/repo-a".to_string(),
            parent_conversation_id: None,
            is_swarm_worker: false,
            session_type: ConversationSessionType::Main,
            step_count: 25,
            call_count: 25,
            created_at_ms: now_ms - 30_000,
            last_modified_ms: now_ms,
            exact: TokenTotals::default(),
            estimated_output_tokens: 0,
            total_cost_usd: 0.25,
            cache_savings_usd: 0.50,
            primary_model_id: "gemini-4-neon".to_string(),
            models_used: vec!["gemini-4-neon".to_string()],
            attributed_account_id: None,
        });
        convs.push(ConversationUsageSummary {
            id: "c2".to_string(),
            title: "Worker Lint Check".to_string(),
            source_kind: "desktop".to_string(),
            workspace_uri: None,
            workspace_name: "repo-b".to_string(),
            workspace_path: "/work/repo-b".to_string(),
            parent_conversation_id: Some("c1".to_string()),
            is_swarm_worker: true,
            session_type: ConversationSessionType::Subagent,
            step_count: 2,
            call_count: 2,
            created_at_ms: now_ms - 10 * day_ms,
            last_modified_ms: now_ms - 10 * day_ms,
            exact: TokenTotals::default(),
            estimated_output_tokens: 0,
            total_cost_usd: 0.01,
            cache_savings_usd: 0.0,
            primary_model_id: "claude-sonnet-4-6".to_string(),
            models_used: vec!["claude-sonnet-4-6".to_string()],
            attributed_account_id: None,
        });

        TokenUsageSnapshot {
            scanned_at_ms: now_ms,
            scan_duration_ms: 5,
            scanned_roots: vec!["/mock".to_string()],
            conversations: convs,
            calls,
            by_model: Vec::new(),
            exact_totals: TokenTotals::default(),
            estimated_output_tokens: 0,
            total_cost_usd: 0.26,
            total_cache_savings_usd: 0.50,
        }
    }

    #[test]
    fn analytics_filtering_include_cache_heatmap_and_pagination() {
        let now_ms = local_midnight_ms(NaiveDate::from_ymd_opt(2026, 12, 16).unwrap())
            + 12 * 3600 * 1000;
        let snap = sample_snapshot(now_ms);

        // 1. Today filter -> only c1 (25 calls), heatmap still reflects 365 days including c2!
        let mut query = TokenUsageQuery::default();
        query.filter.time_range = TokenTimeRange::Today;
        let paged_today = TokenUsageAnalytics::query_report(&snap, &query, now_ms);
        assert_eq!(paged_today.call_count, 25);
        assert_eq!(paged_today.total_tokens, 25 * 5300);
        assert_eq!(paged_today.calls_page.items.len(), 20);
        assert_eq!(paged_today.calls_page.total_items, 25);
        assert_eq!(paged_today.calls_page.total_pages, 2);
        assert_eq!(paged_today.daily_trend.len(), 1);
        assert!(paged_today.heatmap_365.len() >= 365);
        assert_eq!(
            paged_today.heatmap_365.iter().filter(|c| c.call_count > 0).count(),
            2
        );
        assert!(paged_today.heatmap_365.last().unwrap().is_today);
        assert_eq!(paged_today.heatmap_365.first().unwrap().weekday_index, 0); // Monday-aligned

        // Page 2 of calls has remaining 5 items
        query.calls_page = 2;
        let page2 = TokenUsageAnalytics::query_report(&snap, &query, now_ms);
        assert_eq!(page2.calls_page.items.len(), 5);

        // 2. include_cache = false excludes cache_read/cache_write from total_tokens
        query.filter.include_cache = false;
        let no_cache = TokenUsageAnalytics::query_report(&snap, &query, now_ms);
        assert_eq!(no_cache.total_tokens, 25 * 1300);
        assert_eq!(no_cache.all_exact_total_tokens, 25 * 5300);

        // 3. All + Subagent + keyword search
        let sub_filter = TokenUsageFilterState {
            time_range: TokenTimeRange::All,
            session_type: TokenSessionTypeFilter::Subagent,
            search_text: "lint".to_string(),
            ..Default::default()
        };
        let sub_report = TokenUsageAnalytics::build_report(&snap, &sub_filter, now_ms);
        assert_eq!(sub_report.call_count, 2);
        assert_eq!(sub_report.conversation_count, 1);
        assert_eq!(sub_report.model_rows.len(), 1);
        assert_eq!(sub_report.model_rows[0].model_id, "claude-sonnet-4-6");
        assert_eq!(sub_report.session_type_rows.len(), 3);
        assert_eq!(sub_report.session_type_rows[1].call_count, 2);
    }
}
