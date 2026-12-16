//! Read-only, lock-free multi-source Antigravity Token Usage Scanner with WAL-aware 6-tuple
//! fingerprinting, 2.5s coalescing + singleflight, 128-bit `message_id` dedup, strict Exact vs
//! Estimated separation, and lazy per-conversation Turn/Context Audit.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use chrono::Utc;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use tokio::sync::watch;

use antigravity_core::domain::{
    PaidAccountRunwayEngine, QuotaCalibrationEngine, QuotaForecastEngine, QuotaProjection,
    TierClass, TierNormalizer, TokenPricing,
};
use antigravity_core::models::{
    Account, AttributionSpan, ConversationAuditDetail, ConversationSessionType,
    ConversationUsageSummary, ModelUsageBreakdown, ProQuotaForecastResult, QuotaCalibrationResult,
    TokenCallRecord, TokenTotals, TokenUsageSnapshot, ToolUsageCount, TurnUsageRecord,
};
use antigravity_core::paths::expand_tilde;
use antigravity_core::protobuf::token_usage::{
    decode_gen_metadata, decode_step_metadata, hash_message_id, GenMetadataRecord, Hash128,
    StepMetadataRecord,
};
use antigravity_core::storage::{AccountStore, ConfigStore, QuotaHistoryStore};

static RE_PBTXT_TITLE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"title\s*:\s*"((?:\\.|[^"\\])*)""#).unwrap());
static RE_PBTXT_VIEW_TIME: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"last_user_view_time\s*:\s*\{[^}]*?seconds\s*:\s*(\d+)"#).unwrap());

const COALESCE_WINDOW: Duration = Duration::from_millis(2500);
const SQLITE_BUSY_TIMEOUT_MS: u64 = 250;

/// A local Antigravity conversation root directory (`desktop` or `cli`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRoot {
    pub path: PathBuf,
    pub source_kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileFingerprint {
    db_size: u64,
    db_mtime_ms: i64,
    wal_size: u64,
    wal_mtime_ms: i64,
    transcript_size: u64,
    transcript_mtime_ms: i64,
}

#[derive(Debug, Clone)]
struct CachedConversation {
    fingerprint: FileFingerprint,
    summary: ConversationUsageSummary,
    model_breakdowns: HashMap<String, ModelUsageBreakdown>,
    calls: Vec<TokenCallRecord>,
}

#[derive(Debug, Default)]
struct ScannerCache {
    cache_by_key: HashMap<String, CachedConversation>,
}

#[derive(Default)]
struct SingleflightState {
    last_snapshot: Option<TokenUsageSnapshot>,
    last_scan_at: Option<Instant>,
    in_flight: Option<watch::Receiver<Option<TokenUsageSnapshot>>>,
}

#[derive(Debug, Clone)]
struct SummaryIndexMeta {
    title: Option<String>,
    step_count: i64,
    last_modified_ms: i64,
    workspace_uri: Option<String>,
    parent_id: Option<String>,
    nesting_depth: i64,
}

#[derive(Debug, Clone, Default)]
struct AnnotationMeta {
    title: Option<String>,
    last_view_ms: Option<i64>,
}

/// Thread-safe, read-only Antigravity local token usage scanner.
pub struct TokenUsageScanner {
    config_store: Arc<ConfigStore>,
    quota_history_store: Arc<QuotaHistoryStore>,
    #[allow(dead_code)]
    account_store: Arc<AccountStore>,
    cache: Arc<Mutex<ScannerCache>>,
    singleflight: Arc<tokio::sync::Mutex<SingleflightState>>,
}

impl std::fmt::Debug for TokenUsageScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenUsageScanner").finish()
    }
}

impl TokenUsageScanner {
    pub fn new(
        config_store: Arc<ConfigStore>,
        quota_history_store: Arc<QuotaHistoryStore>,
        account_store: Arc<AccountStore>,
    ) -> Self {
        Self {
            config_store,
            quota_history_store,
            account_store,
            cache: Arc::new(Mutex::new(ScannerCache::default())),
            singleflight: Arc::new(tokio::sync::Mutex::new(SingleflightState::default())),
        }
    }

    /// Resolve scan roots:
    /// 1. `ANTIGRAVITY_DATA_DIR` env var
    /// 2. `config.custom_antigravity_data_dir`
    /// 3. `~/.gemini/antigravity` (desktop) + `~/.gemini/antigravity-cli` (cli, if present)
    pub fn scan_roots(&self) -> Vec<ScanRoot> {
        let env_dir = std::env::var("ANTIGRAVITY_DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let cfg_dir = self
            .config_store
            .load()
            .custom_antigravity_data_dir
            .trim()
            .to_string();
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        Self::resolve_scan_roots(env_dir.as_deref(), &cfg_dir, &home)
    }

    /// Pure root resolver for deterministic testing without mutating global env vars.
    pub fn resolve_scan_roots(
        env_antigravity_data_dir: Option<&str>,
        config_custom_data_dir: &str,
        home_dir: &Path,
    ) -> Vec<ScanRoot> {
        let custom = env_antigravity_data_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let c = config_custom_data_dir.trim();
                (!c.is_empty()).then_some(c)
            });

        if let Some(raw_custom) = custom {
            return vec![ScanRoot {
                path: expand_tilde(raw_custom),
                source_kind: "desktop".to_string(),
            }];
        }

        let mut roots = vec![ScanRoot {
            path: home_dir.join(".gemini").join("antigravity"),
            source_kind: "desktop".to_string(),
        }];
        let cli_root = home_dir.join(".gemini").join("antigravity-cli");
        if cli_root.exists() {
            roots.push(ScanRoot {
                path: cli_root,
                source_kind: "cli".to_string(),
            });
        }
        roots
    }

    /// Clear cached per-conversation fingerprints and coalesced snapshot.
    pub async fn invalidate_cache(&self) {
        {
            let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            c.cache_by_key.clear();
        }
        let mut sf = self.singleflight.lock().await;
        sf.last_snapshot = None;
        sf.last_scan_at = None;
    }

    /// Coalesced async scan (returns cached snapshot within 2.5s unless `force == true`,
    /// deduplicating concurrent callers via singleflight).
    pub async fn scan(
        &self,
        force: bool,
        attribution_spans: Vec<AttributionSpan>,
    ) -> TokenUsageSnapshot {
        let rx_to_wait = {
            let mut sf = self.singleflight.lock().await;
            if !force {
                if let (Some(snap), Some(ts)) = (sf.last_snapshot.as_ref(), sf.last_scan_at) {
                    if ts.elapsed() < COALESCE_WINDOW {
                        return snap.clone();
                    }
                }
            }
            if let Some(existing_rx) = sf.in_flight.as_ref() {
                Some(existing_rx.clone())
            } else {
                let (tx, rx) = watch::channel::<Option<TokenUsageSnapshot>>(None);
                sf.in_flight = Some(rx.clone());

                let roots = self.scan_roots();
                let cache = Arc::clone(&self.cache);
                let singleflight = Arc::clone(&self.singleflight);

                // Detached task guarantees all singleflight waiters receive the result even if
                // the initiating caller drops its future.
                tokio::spawn(async move {
                    let result = tokio::task::spawn_blocking(move || {
                        perform_scan(&roots, &cache, &attribution_spans)
                    })
                    .await
                    .unwrap_or_default();

                    {
                        let mut guard = singleflight.lock().await;
                        guard.last_snapshot = Some(result.clone());
                        guard.last_scan_at = Some(Instant::now());
                        guard.in_flight = None;
                    }
                    let _ = tx.send(Some(result));
                });

                Some(rx)
            }
        };

        if let Some(mut rx) = rx_to_wait {
            loop {
                if let Some(snap) = rx.borrow().clone() {
                    return snap;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }
        TokenUsageSnapshot::default()
    }

    /// Synchronous scan bypassing coalescing (still uses the 6-tuple fingerprint cache).
    pub fn scan_blocking(&self, attribution_spans: &[AttributionSpan]) -> TokenUsageSnapshot {
        let roots = self.scan_roots();
        perform_scan(&roots, &self.cache, attribution_spans)
    }

    /// On-demand lazy audit for a single conversation (turns, peak context, compactions,
    /// top tools, active files, swarm children).
    pub fn load_conversation_audit(&self, conversation_id: &str) -> ConversationAuditDetail {
        let roots = self.scan_roots();
        Self::load_conversation_audit_in_roots(conversation_id, &roots)
    }

    pub fn load_conversation_audit_in_roots(
        conversation_id: &str,
        roots: &[ScanRoot],
    ) -> ConversationAuditDetail {
        for root in roots {
            let db_path = root
                .path
                .join("conversations")
                .join(format!("{conversation_id}.db"));
            let transcript_path = root
                .path
                .join("brain")
                .join(conversation_id)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");

            if db_path.exists() || transcript_path.exists() {
                let turns = parse_turns(&db_path, &transcript_path);
                let mut peak_context: u64 = 0;
                let mut primary_model = "gemini-3.8-flash".to_string();

                for t in &turns {
                    if let Some(ex) = t.exact {
                        let ctx = ex
                            .input_tokens
                            .wrapping_add(ex.cache_read_tokens)
                            .wrapping_add(ex.cache_write_tokens);
                        if ctx > peak_context {
                            peak_context = ctx;
                        }
                    }
                    if t.model_id != "unknown" {
                        primary_model = t.model_id.clone();
                    }
                }

                let (compactions, top_tools, active_files) =
                    parse_transcript_context_audit(&transcript_path);
                let children = find_child_conversations(conversation_id, &root.path);

                return ConversationAuditDetail {
                    conversation_id: conversation_id.to_string(),
                    turns,
                    peak_context_tokens: peak_context,
                    context_window_limit: TokenPricing::context_window_limit(&primary_model),
                    compaction_step_indices: compactions,
                    top_tools,
                    active_files,
                    child_conversation_ids: children,
                };
            }
        }

        ConversationAuditDetail {
            conversation_id: conversation_id.to_string(),
            turns: Vec::new(),
            peak_context_tokens: 0,
            context_window_limit: 256_000,
            compaction_step_indices: Vec::new(),
            top_tools: Vec::new(),
            active_files: Vec::new(),
            child_conversation_ids: Vec::new(),
        }
    }

    /// Compute Quota Calibration + 14-Day Pro Forecast combining SQLite quota history & scanned
    /// token usage. Strictly aligns token spend to the `[obs_min_ms, obs_max_ms]` span observed in
    /// SQLite quota history.
    pub fn compute_calibration_and_forecast(
        &self,
        accounts: &[Account],
        snapshot: &TokenUsageSnapshot,
        _attribution_spans: &[AttributionSpan],
        window_days: i64,
    ) -> (QuotaCalibrationResult, ProQuotaForecastResult) {
        self.compute_calibration_and_forecast_at(
            accounts,
            snapshot,
            window_days,
            Utc::now().timestamp_millis(),
        )
    }

    pub fn compute_calibration_and_forecast_at(
        &self,
        accounts: &[Account],
        snapshot: &TokenUsageSnapshot,
        window_days: i64,
        now_ms: i64,
    ) -> (QuotaCalibrationResult, ProQuotaForecastResult) {
        let clamped_days = window_days.clamp(1, 180);
        let since_ms = now_ms - clamped_days * 24 * 3600 * 1000;
        let obs = self
            .quota_history_store
            .query(None, None, since_ms, None, QuotaHistoryStore::DEFAULT_QUERY_LIMIT)
            .unwrap_or_default();

        // Include all enabled paid accounts (PRO + ULTRA), weighted relative to 1x Pro.
        let paid_accounts: Vec<&Account> = accounts
            .iter()
            .filter(|acc| {
                if acc.disabled || acc.pending_oauth {
                    return false;
                }
                let raw = acc
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier.as_deref().or(q.tier_id.as_deref()));
                let tier = TierNormalizer::normalize(raw);
                matches!(tier.tier_class, TierClass::Pro | TierClass::Ultra)
            })
            .collect();

        let in_scope_accounts: Vec<&Account> = if paid_accounts.is_empty() {
            accounts.iter().collect()
        } else {
            paid_accounts
        };
        let in_scope_ids: HashSet<String> = in_scope_accounts.iter().map(|a| a.id.clone()).collect();

        let mut account_multipliers: HashMap<String, f64> = HashMap::new();
        for acc in &in_scope_accounts {
            let raw = acc
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.as_deref().or(q.tier_id.as_deref()));
            let tier = TierNormalizer::normalize(raw);
            let m = PaidAccountRunwayEngine::capacity_multiplier(&tier);
            account_multipliers.insert(acc.id.clone(), if m > 0.0 { m } else { 1.0 });
        }

        // Exact time span covered by quota observations for in-scope accounts.
        let mut obs_min_ms: Option<i64> = None;
        let mut obs_max_ms: Option<i64> = None;
        for o in &obs {
            if in_scope_ids.contains(&o.account_id)
                && matches!(
                    o.metric.as_str(),
                    "gemini-weekly" | "gemini-5h" | "3p-weekly" | "3p-5h"
                )
            {
                obs_min_ms = Some(obs_min_ms.map_or(o.observed_at, |cur| cur.min(o.observed_at)));
                obs_max_ms = Some(obs_max_ms.map_or(o.observed_at, |cur| cur.max(o.observed_at)));
            }
        }

        let (cal_window_start_ms, cal_window_end_ms) = match (obs_min_ms, obs_max_ms) {
            (Some(lo), Some(hi)) if hi > lo => (since_ms.max(lo), now_ms.min(hi)),
            _ => (since_ms, now_ms),
        };

        let by_model_calibrated =
            Self::aggregate_models(&snapshot.calls, cal_window_start_ms, cal_window_end_ms);
        let by_model_14d = Self::aggregate_models(&snapshot.calls, since_ms, now_ms);

        let window_convs: Vec<&ConversationUsageSummary> = snapshot
            .conversations
            .iter()
            .filter(|c| {
                c.last_modified_ms >= cal_window_start_ms && c.last_modified_ms <= cal_window_end_ms
            })
            .collect();
        let attributed_count = window_convs
            .iter()
            .filter(|c| c.attributed_account_id.is_some())
            .count();
        let coverage = if window_convs.is_empty() {
            0.0
        } else {
            attributed_count as f64 / window_convs.len() as f64
        };

        let rem_sum: f64 = in_scope_accounts
            .iter()
            .map(|a| {
                let eff_q = a.quota.as_ref().map(|q| QuotaProjection::effective_at(q, now_ms));
                let wk_pct = eff_q
                    .as_ref()
                    .and_then(|q| q.quota_summary_groups.as_deref())
                    .unwrap_or(&[])
                    .iter()
                    .flat_map(|g| g.windows.iter())
                    .find(|w| {
                        w.id.to_lowercase().contains("gemini")
                            && w.period.to_lowercase().contains("week")
                    })
                    .map(|w| w.percentage)
                    .unwrap_or(0);
                let weight = account_multipliers.get(&a.id).copied().unwrap_or(1.0);
                (wk_pct as f64 / 100.0) * weight
            })
            .sum();

        let cal = QuotaCalibrationEngine::calibrate(
            &obs,
            &in_scope_ids,
            &account_multipliers,
            &by_model_calibrated,
            coverage,
            cal_window_start_ms,
            cal_window_end_ms,
            rem_sum,
            now_ms,
        );

        let forecast = QuotaForecastEngine::forecast_14_days(accounts, &cal, &by_model_14d, now_ms);
        (cal, forecast)
    }

    /// Parse workspace name & filesystem path from Antigravity `workspace_uris` column.
    pub fn parse_workspace_info(raw: Option<&str>) -> (String, String) {
        let Some(raw) = raw else {
            return ("未关联工作区".to_string(), String::new());
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return ("未关联工作区".to_string(), String::new());
        }

        let mut first_entry = trimmed.to_string();
        if trimmed.starts_with('[') {
            if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
                if let Some(first) = arr.into_iter().find(|s| !s.trim().is_empty()) {
                    first_entry = first;
                }
            }
        } else if trimmed.contains('\n') {
            if let Some(first) = trimmed.lines().find(|l| !l.trim().is_empty()) {
                first_entry = first.to_string();
            }
        }

        let normalized_path = if first_entry.to_ascii_lowercase().starts_with("file://") {
            if let Ok(url) = url::Url::parse(&first_entry) {
                if let Ok(pb) = url.to_file_path() {
                    pb.to_string_lossy().into_owned()
                } else {
                    percent_decode_lossy(url.path())
                }
            } else {
                let stripped = &first_entry["file://".len()..];
                percent_decode_lossy(stripped)
            }
        } else {
            percent_decode_lossy(&first_entry)
        };

        let clean_path = normalized_path.trim().to_string();
        if clean_path.is_empty() {
            return ("未关联工作区".to_string(), String::new());
        }
        let name = Path::new(&clean_path)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&clean_path)
            .to_string();
        (name, clean_path)
    }

    fn aggregate_models(
        calls: &[TokenCallRecord],
        from_ms: i64,
        to_ms: i64,
    ) -> Vec<ModelUsageBreakdown> {
        let mut agg: HashMap<String, ModelUsageBreakdown> = HashMap::new();
        for call in calls {
            if call.timestamp_ms < from_ms || call.timestamp_ms > to_ms {
                continue;
            }
            let cur = agg
                .entry(call.model_id.clone())
                .or_insert_with(|| ModelUsageBreakdown {
                    model_id: call.model_id.clone(),
                    exact: TokenTotals::default(),
                    estimated_output_tokens: 0,
                    turn_count: 0,
                    estimated_cost_usd: 0.0,
                    cache_savings_usd: 0.0,
                });
            cur.exact.add(&call.exact);
            cur.estimated_output_tokens = cur
                .estimated_output_tokens
                .wrapping_add(call.estimated_output_tokens);
            cur.turn_count += 1;
            let cost = if call.cost_usd > 0.0 {
                call.cost_usd
            } else if call.exact.total_tokens() > 0 {
                TokenPricing::calculate_cost(&call.exact, &call.model_id, Some(call.timestamp_ms))
                    .cost_usd
            } else {
                0.0
            };
            cur.estimated_cost_usd += cost;
            cur.cache_savings_usd += call.cache_savings_usd;
        }

        let mut list: Vec<ModelUsageBreakdown> = agg.into_values().collect();
        list.sort_by(|a, b| b.exact.total_tokens().cmp(&a.exact.total_tokens()));
        list
    }
}

// MARK: - Core Scan Pipeline

fn perform_scan(
    roots: &[ScanRoot],
    cache: &Arc<Mutex<ScannerCache>>,
    attribution_spans: &[AttributionSpan],
) -> TokenUsageSnapshot {
    let started_at = Instant::now();
    type BestConversationEntry = (
        ConversationUsageSummary,
        HashMap<String, ModelUsageBreakdown>,
        Vec<TokenCallRecord>,
    );
    let mut best_by_conv_id: HashMap<String, BestConversationEntry> = HashMap::new();

    for root in roots {
        let summaries_meta = load_conversation_summaries_index(&root.path);
        let annotations_meta = load_annotations_titles(&root.path);
        let conv_dir = root.path.join("conversations");
        let brain_dir = root.path.join("brain");

        let mut all_ids: HashSet<String> = HashSet::new();
        all_ids.extend(summaries_meta.keys().cloned());
        all_ids.extend(annotations_meta.keys().cloned());

        if let Ok(entries) = fs::read_dir(&conv_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) == Some("db") {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        if !stem.is_empty() {
                            all_ids.insert(stem.to_string());
                        }
                    }
                }
            }
        }

        for conv_id in all_ids {
            let db_path = conv_dir.join(format!("{conv_id}.db"));
            let transcript_path = brain_dir
                .join(&conv_id)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            let fp = compute_fingerprint(&db_path, &transcript_path);
            let cache_key = format!("{}|{}", root.source_kind, conv_id);

            let cached_hit = {
                let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                guard.cache_by_key.get(&cache_key).and_then(|hit| {
                    if hit.fingerprint == fp {
                        Some((
                            hit.summary.clone(),
                            hit.model_breakdowns.clone(),
                            hit.calls.clone(),
                        ))
                    } else {
                        None
                    }
                })
            };

            let (mut summary, breakdowns, calls) = if let Some(hit) = cached_hit {
                hit
            } else {
                let parsed = scan_single_conversation(
                    &conv_id,
                    &root.source_kind,
                    &db_path,
                    &transcript_path,
                    summaries_meta.get(&conv_id),
                    annotations_meta.get(&conv_id),
                    attribution_spans,
                );
                {
                    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                    guard.cache_by_key.insert(
                        cache_key,
                        CachedConversation {
                            fingerprint: fp,
                            summary: parsed.0.clone(),
                            model_breakdowns: parsed.1.clone(),
                            calls: parsed.2.clone(),
                        },
                    );
                }
                parsed
            };

            // Refresh attribution span match when spans are provided on a cache hit.
            if !attribution_spans.is_empty() {
                summary.attributed_account_id =
                    match_attribution_span(summary.last_modified_ms, attribution_spans);
            }

            // Prefer richer evidence when same conversation exists in Desktop and CLI.
            let should_replace = match best_by_conv_id.get(&conv_id) {
                None => true,
                Some(existing) => {
                    let new_tot = summary.exact.total_tokens();
                    let old_tot = existing.0.exact.total_tokens();
                    new_tot > old_tot || (new_tot == old_tot && calls.len() > existing.2.len())
                }
            };
            if should_replace {
                best_by_conv_id.insert(conv_id, (summary, breakdowns, calls));
            }
        }
    }

    let mut conv_list: Vec<ConversationUsageSummary> = Vec::with_capacity(best_by_conv_id.len());
    let mut all_calls: Vec<TokenCallRecord> = Vec::new();
    let mut agg_by_model: HashMap<String, ModelUsageBreakdown> = HashMap::new();
    let mut grand_exact = TokenTotals::default();
    let mut grand_est: u64 = 0;
    let mut grand_cost = 0.0;
    let mut grand_savings = 0.0;

    for (_, (summary, breakdowns, calls)) in best_by_conv_id {
        grand_exact.add(&summary.exact);
        grand_est = grand_est.wrapping_add(summary.estimated_output_tokens);
        grand_cost += summary.total_cost_usd;
        grand_savings += summary.cache_savings_usd;

        for (mid, br) in breakdowns {
            let cur = agg_by_model
                .entry(mid.clone())
                .or_insert_with(|| ModelUsageBreakdown {
                    model_id: mid,
                    exact: TokenTotals::default(),
                    estimated_output_tokens: 0,
                    turn_count: 0,
                    estimated_cost_usd: 0.0,
                    cache_savings_usd: 0.0,
                });
            cur.exact.add(&br.exact);
            cur.estimated_output_tokens = cur
                .estimated_output_tokens
                .wrapping_add(br.estimated_output_tokens);
            cur.turn_count += br.turn_count;
            cur.estimated_cost_usd += br.estimated_cost_usd;
            cur.cache_savings_usd += br.cache_savings_usd;
        }

        all_calls.extend(calls);
        conv_list.push(summary);
    }

    conv_list.sort_by(|a, b| {
        b.last_modified_ms
            .cmp(&a.last_modified_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    all_calls.sort_by(|a, b| {
        b.timestamp_ms
            .cmp(&a.timestamp_ms)
            .then_with(|| b.step_index.cmp(&a.step_index))
    });
    let mut sorted_models: Vec<ModelUsageBreakdown> = agg_by_model.into_values().collect();
    sorted_models.sort_by(|a, b| b.exact.total_tokens().cmp(&a.exact.total_tokens()));

    let elapsed_ms = (started_at.elapsed().as_millis() as i64).max(1);

    TokenUsageSnapshot {
        scanned_at_ms: Utc::now().timestamp_millis(),
        scan_duration_ms: elapsed_ms,
        scanned_roots: roots
            .iter()
            .map(|r| r.path.to_string_lossy().into_owned())
            .collect(),
        conversations: conv_list,
        calls: all_calls,
        by_model: sorted_models,
        exact_totals: grand_exact,
        estimated_output_tokens: grand_est,
        total_cost_usd: TokenPricing::round4(grand_cost),
        total_cache_savings_usd: TokenPricing::round4(grand_savings),
    }
}

// MARK: - Read-Only SQLite & File Parsers

fn open_readonly_sqlite(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS));
    let _ = conn.execute_batch(
        "PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 67108864;",
    );
    Some(conn)
}

fn load_conversation_summaries_index(root_dir: &Path) -> HashMap<String, SummaryIndexMeta> {
    let db_path = root_dir.join("conversation_summaries.db");
    let Some(conn) = open_readonly_sqlite(&db_path) else {
        return HashMap::new();
    };

    let mut parents: HashMap<String, String> = HashMap::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT conversation_id, parent_id FROM conversation_parents")
    {
        if let Ok(rows) = stmt.query_map([], |row| {
            let cid: Option<String> = row.get(0)?;
            let pid: Option<String> = row.get(1)?;
            Ok((cid.unwrap_or_default(), pid.unwrap_or_default()))
        }) {
            for (c, p) in rows.flatten() {
                if !c.is_empty() && !p.is_empty() {
                    parents.insert(c, p);
                }
            }
        }
    }

    let mut map: HashMap<String, SummaryIndexMeta> = HashMap::new();

    // Rich schema with `nesting_depth`
    if let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title, step_count, last_modified_time, workspace_uris, \
         parent_conversation_id, nesting_depth FROM conversation_summaries",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<i64>>(6)?.unwrap_or(0),
            ))
        }) {
            for (id, title, steps, mtime, ws, parent, depth) in rows.flatten() {
                if id.is_empty() {
                    continue;
                }
                let mtime_ms = normalize_epoch_ms(mtime);
                let parent_val = parent
                    .filter(|s| !s.is_empty())
                    .or_else(|| parents.get(&id).cloned());
                map.insert(
                    id,
                    SummaryIndexMeta {
                        title,
                        step_count: steps,
                        last_modified_ms: mtime_ms,
                        workspace_uri: ws,
                        parent_id: parent_val,
                        nesting_depth: depth,
                    },
                );
            }
            return map;
        }
    }

    // Legacy fallback without `nesting_depth`
    if let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title, step_count, last_modified_time, workspace_uris, \
         parent_conversation_id FROM conversation_summaries",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        }) {
            for (id, title, steps, mtime, ws, parent) in rows.flatten() {
                if id.is_empty() {
                    continue;
                }
                let mtime_ms = normalize_epoch_ms(mtime);
                let parent_val = parent
                    .filter(|s| !s.is_empty())
                    .or_else(|| parents.get(&id).cloned());
                map.insert(
                    id,
                    SummaryIndexMeta {
                        title,
                        step_count: steps,
                        last_modified_ms: mtime_ms,
                        workspace_uri: ws,
                        parent_id: parent_val,
                        nesting_depth: 0,
                    },
                );
            }
        }
    }

    map
}

fn load_annotations_titles(root_dir: &Path) -> HashMap<String, AnnotationMeta> {
    let dir = root_dir.join("annotations");
    let Ok(entries) = fs::read_dir(&dir) else {
        return HashMap::new();
    };
    let mut map = HashMap::new();

    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("pbtxt") {
            continue;
        }
        let Some(cid) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let title = RE_PBTXT_TITLE
            .captures(&text)
            .and_then(|c| c.get(1))
            .map(|m| unescape_pbtxt(m.as_str()));
        let last_view_ms = RE_PBTXT_VIEW_TIME
            .captures(&text)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .map(|sec| sec * 1000);
        map.insert(
            cid.to_string(),
            AnnotationMeta {
                title,
                last_view_ms,
            },
        );
    }
    map
}

fn scan_single_conversation(
    conv_id: &str,
    source_kind: &str,
    db_path: &Path,
    transcript_path: &Path,
    index_meta: Option<&SummaryIndexMeta>,
    annotation_meta: Option<&AnnotationMeta>,
    attribution_spans: &[AttributionSpan],
) -> (
    ConversationUsageSummary,
    HashMap<String, ModelUsageBreakdown>,
    Vec<TokenCallRecord>,
) {
    let turns = parse_turns(db_path, transcript_path);
    let mut is_swarm = false;
    let mut step_count = index_meta
        .map(|m| m.step_count)
        .unwrap_or(turns.len() as i64);
    let mut created_ms: i64 = turns.first().map(|t| t.timestamp_ms).unwrap_or(0);

    if let Some(conn) = open_readonly_sqlite(db_path) {
        // Hex check for "Native swarm worker" (4e617469766520737761726d20776f726b6572)
        if conn
            .query_row(
                "SELECT 1 FROM trajectory_metadata_blob WHERE id = 'main' \
                 AND instr(data, X'4e617469766520737761726d20776f726b6572') > 0 LIMIT 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .is_ok()
        {
            is_swarm = true;
        }
        if let Ok(sc) = conn.query_row("SELECT IFNULL(MAX(idx)+1, 0) FROM steps", [], |row| {
            row.get::<_, i64>(0)
        }) {
            if sc > 0 {
                step_count = sc;
            }
        }
        if let Ok(Some(first_meta)) = conn.query_row(
            "SELECT metadata FROM steps WHERE idx = 0 LIMIT 1",
            [],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        ) {
            if let Some(ts) = decode_step_metadata(&first_meta).timestamp_ms {
                created_ms = ts;
            }
        }
    }

    let (ws_name, ws_path) = TokenUsageScanner::parse_workspace_info(
        index_meta.and_then(|m| m.workspace_uri.as_deref()),
    );

    let has_parent = index_meta
        .and_then(|m| m.parent_id.as_deref())
        .is_some_and(|p| !p.is_empty());
    let nesting_depth = index_meta.map(|m| m.nesting_depth).unwrap_or(0);

    let session_type = if is_swarm || has_parent || nesting_depth > 0 {
        ConversationSessionType::Subagent
    } else if source_kind == "desktop" || source_kind == "cli" {
        ConversationSessionType::Main
    } else {
        ConversationSessionType::Other
    };

    let title = annotation_meta
        .and_then(|a| a.title.as_deref())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            index_meta
                .and_then(|m| m.title.as_deref())
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string)
        .unwrap_or_else(|| conv_id.chars().take(12).collect());

    let mut exact = TokenTotals::default();
    let mut est_out: u64 = 0;
    let mut total_cost = 0.0;
    let mut total_savings = 0.0;
    let mut breakdowns: HashMap<String, ModelUsageBreakdown> = HashMap::new();
    let mut last_turn_ms: i64 = 0;
    let mut call_records: Vec<TokenCallRecord> = Vec::with_capacity(turns.len());

    let fallback_ts_ms = index_meta
        .map(|m| m.last_modified_ms)
        .unwrap_or(0)
        .max(annotation_meta.and_then(|a| a.last_view_ms).unwrap_or(0));

    for t in &turns {
        let effective_ts = if t.timestamp_ms > 0 {
            t.timestamp_ms
        } else {
            fallback_ts_ms
        };
        if effective_ts > last_turn_ms {
            last_turn_ms = effective_ts;
        }
        if let Some(ex) = t.exact {
            exact.add(&ex);
        }
        est_out = est_out.wrapping_add(t.estimated_output_tokens);
        total_cost += t.cost_usd;
        total_savings += t.cache_savings_usd;

        let br = breakdowns
            .entry(t.model_id.clone())
            .or_insert_with(|| ModelUsageBreakdown {
                model_id: t.model_id.clone(),
                exact: TokenTotals::default(),
                estimated_output_tokens: 0,
                turn_count: 0,
                estimated_cost_usd: 0.0,
                cache_savings_usd: 0.0,
            });
        if let Some(ex) = t.exact {
            br.exact.add(&ex);
        }
        br.estimated_output_tokens = br
            .estimated_output_tokens
            .wrapping_add(t.estimated_output_tokens);
        br.turn_count += 1;
        br.estimated_cost_usd += t.cost_usd;
        br.cache_savings_usd += t.cache_savings_usd;

        call_records.push(TokenCallRecord {
            id: format!("{conv_id}-{}-{effective_ts}", t.step_index),
            conversation_id: conv_id.to_string(),
            conversation_title: title.clone(),
            session_type,
            source_kind: source_kind.to_string(),
            workspace_name: ws_name.clone(),
            workspace_path: ws_path.clone(),
            step_index: t.step_index,
            timestamp_ms: effective_ts,
            model_id: t.model_id.clone(),
            exact: t.exact.unwrap_or_default(),
            estimated_output_tokens: t.estimated_output_tokens,
            cost_usd: t.cost_usd,
            cache_savings_usd: t.cache_savings_usd,
            ttft_seconds: t.ttft_seconds,
        });
    }

    let last_mod_ms = index_meta
        .map(|m| m.last_modified_ms)
        .unwrap_or(0)
        .max(annotation_meta.and_then(|a| a.last_view_ms).unwrap_or(0))
        .max(last_turn_ms);

    let primary_model = breakdowns
        .values()
        .max_by(|a, b| {
            a.exact
                .total_tokens()
                .cmp(&b.exact.total_tokens())
                .then_with(|| a.turn_count.cmp(&b.turn_count))
                .then_with(|| b.model_id.cmp(&a.model_id))
        })
        .map(|b| b.model_id.clone())
        .unwrap_or_else(|| "unknown".to_string());

    let mut models_used: Vec<String> = breakdowns.keys().cloned().collect();
    models_used.sort();

    let attributed_account_id = match_attribution_span(last_mod_ms, attribution_spans);

    let summary = ConversationUsageSummary {
        id: conv_id.to_string(),
        title,
        source_kind: source_kind.to_string(),
        workspace_uri: index_meta.and_then(|m| m.workspace_uri.clone()),
        workspace_name: ws_name,
        workspace_path: ws_path,
        parent_conversation_id: index_meta.and_then(|m| m.parent_id.clone()),
        is_swarm_worker: is_swarm,
        session_type,
        step_count,
        call_count: call_records.len() as i64,
        created_at_ms: created_ms,
        last_modified_ms: last_mod_ms,
        exact,
        estimated_output_tokens: est_out,
        total_cost_usd: TokenPricing::round4(total_cost),
        cache_savings_usd: TokenPricing::round4(total_savings),
        primary_model_id: primary_model,
        models_used,
        attributed_account_id,
    };

    (summary, breakdowns, call_records)
}

fn parse_turns(db_path: &Path, transcript_path: &Path) -> Vec<TurnUsageRecord> {
    let mut turns: Vec<TurnUsageRecord> = Vec::new();
    let mut seen_message_hashes: HashSet<Hash128> = HashSet::new();
    let empty_dynamic_map: HashMap<u64, String> = HashMap::new();

    if let Some(conn) = open_readonly_sqlite(db_path) {
        // Query only step_type = 15 (Planner Response) to skip large overflow payloads
        let step_rows: Vec<(i64, Option<Vec<u8>>)> = conn
            .prepare("SELECT idx, metadata FROM steps WHERE step_type = 15 ORDER BY idx ASC")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<Vec<u8>>>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();

        let mut needs_gen_meta = false;
        let mut parsed_steps: Vec<(i64, StepMetadataRecord)> = Vec::with_capacity(step_rows.len());
        for (idx, meta_blob) in step_rows {
            let meta = meta_blob
                .as_deref()
                .map(decode_step_metadata)
                .unwrap_or_default();
            if meta.usage.is_none() || meta.usage.as_ref().and_then(|u| u.model_enum).is_none() {
                needs_gen_meta = true;
            }
            parsed_steps.push((idx, meta));
        }

        // Load gen_metadata on-demand only when step metadata lacked usage or model_enum
        let mut gen_by_step: HashMap<i64, GenMetadataRecord> = HashMap::new();
        if needs_gen_meta {
            if let Ok(mut stmt) = conn.prepare("SELECT data FROM gen_metadata") {
                if let Ok(rows) = stmt.query_map([], |row| row.get::<_, Option<Vec<u8>>>(0)) {
                    for blob in rows.flatten().flatten() {
                        let g = decode_gen_metadata(&blob);
                        for &step_idx in &g.step_indices {
                            gen_by_step.insert(step_idx as i64, g.clone());
                        }
                    }
                }
            }
        }

        for (idx, meta) in parsed_steps {
            let gen = gen_by_step.get(&idx);
            let usage = meta
                .usage
                .as_ref()
                .or_else(|| gen.and_then(|g| g.usage.as_ref()));
            let ts_ms = meta.timestamp_ms.unwrap_or(0);

            if let Some(u) = usage {
                if let Some(mid) = u.message_id.as_deref() {
                    let h = hash_message_id(mid);
                    if !seen_message_hashes.insert(h) {
                        continue;
                    }
                }
                let model_id = TokenPricing::resolve_model_id(
                    None,
                    gen.and_then(|g| g.response_model.as_deref()),
                    u.model_enum
                        .or_else(|| gen.and_then(|g| g.model_enum_numeric))
                        .or(meta.fallback_model_enum),
                    gen.and_then(|g| g.model_enum_placeholder.as_deref()),
                    &empty_dynamic_map,
                );
                let totals = TokenTotals {
                    input_tokens: u.input_tokens,
                    output_tokens: u.output_tokens,
                    thinking_tokens: u.thinking_tokens,
                    cache_read_tokens: u.cache_read_tokens,
                    cache_write_tokens: u.cache_write_tokens,
                };
                let cost = TokenPricing::calculate_cost(
                    &totals,
                    &model_id,
                    (ts_ms > 0).then_some(ts_ms),
                );
                turns.push(TurnUsageRecord {
                    step_index: idx,
                    timestamp_ms: ts_ms,
                    model_id,
                    exact: Some(totals),
                    estimated_output_tokens: 0,
                    ttft_seconds: gen.and_then(|g| g.ttft_seconds),
                    streaming_duration_seconds: gen.and_then(|g| g.streaming_duration_seconds),
                    cost_usd: cost.cost_usd,
                    cache_savings_usd: cost.cache_savings_usd,
                    message_id: u.message_id.clone(),
                });
            } else {
                // Heuristic fallback on step_payload length — strictly separated from Exact.
                let payload_len: i64 = conn
                    .query_row(
                        "SELECT LENGTH(step_payload) FROM steps WHERE idx = ?1",
                        params![idx],
                        |row| row.get::<_, Option<i64>>(0),
                    )
                    .ok()
                    .flatten()
                    .unwrap_or(0);
                let est = ((payload_len.max(0) + 3) / 4).max(1) as u64;
                let model_id = TokenPricing::resolve_model_id(
                    None,
                    gen.and_then(|g| g.response_model.as_deref()),
                    gen.and_then(|g| g.model_enum_numeric)
                        .or(meta.fallback_model_enum),
                    gen.and_then(|g| g.model_enum_placeholder.as_deref()),
                    &empty_dynamic_map,
                );
                turns.push(TurnUsageRecord {
                    step_index: idx,
                    timestamp_ms: ts_ms,
                    model_id,
                    exact: None,
                    estimated_output_tokens: est,
                    ttft_seconds: gen.and_then(|g| g.ttft_seconds),
                    streaming_duration_seconds: gen.and_then(|g| g.streaming_duration_seconds),
                    cost_usd: 0.0,
                    cache_savings_usd: 0.0,
                    message_id: None,
                });
            }
        }
    }

    // Fallback to transcript.jsonl if db yielded no turns
    if turns.is_empty() {
        if let Ok(content) = fs::read_to_string(transcript_path) {
            for line in content.lines() {
                if line.is_empty() {
                    continue;
                }
                let Ok(obj) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if obj.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") {
                    continue;
                }
                let idx = obj
                    .get("step_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(turns.len() as i64);
                let model = obj
                    .get("model")
                    .and_then(Value::as_str)
                    .map(|s| s.to_lowercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown".to_string());
                let ts_ms = obj
                    .get("created_at")
                    .and_then(Value::as_str)
                    .and_then(QuotaProjection::parse_rfc3339_ms)
                    .unwrap_or(0);

                if let Some(in_tok) = json_u64(obj.get("input_tokens")) {
                    let out_tok = json_u64(obj.get("response_output_tokens"))
                        .or_else(|| json_u64(obj.get("output_tokens")))
                        .unwrap_or(0);
                    let think_tok = json_u64(obj.get("thinking_tokens")).unwrap_or(0);
                    let cr_tok = json_u64(obj.get("cache_read_tokens")).unwrap_or(0);
                    let cw_tok = json_u64(obj.get("cache_write_tokens")).unwrap_or(0);
                    let totals = TokenTotals {
                        input_tokens: in_tok,
                        output_tokens: out_tok,
                        thinking_tokens: think_tok,
                        cache_read_tokens: cr_tok,
                        cache_write_tokens: cw_tok,
                    };
                    let cost = TokenPricing::calculate_cost(
                        &totals,
                        &model,
                        (ts_ms > 0).then_some(ts_ms),
                    );
                    turns.push(TurnUsageRecord {
                        step_index: idx,
                        timestamp_ms: ts_ms,
                        model_id: model,
                        exact: Some(totals),
                        estimated_output_tokens: 0,
                        ttft_seconds: None,
                        streaming_duration_seconds: None,
                        cost_usd: cost.cost_usd,
                        cache_savings_usd: cost.cache_savings_usd,
                        message_id: obj
                            .get("message_id")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    });
                }
            }
        }
    }

    turns
}

fn parse_transcript_context_audit(
    transcript_path: &Path,
) -> (Vec<i64>, Vec<ToolUsageCount>, Vec<String>) {
    let Ok(content) = fs::read_to_string(transcript_path) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let mut compactions: Vec<i64> = Vec::new();
    let mut tool_counts: HashMap<String, i64> = HashMap::new();
    let mut files: Vec<String> = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();

    for line in content.lines() {
        if line.is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(rec_type) = obj.get("type").and_then(Value::as_str) else {
            continue;
        };
        let idx = obj.get("step_index").and_then(Value::as_i64).unwrap_or(0);
        if rec_type == "CHECKPOINT" || rec_type == "CONTEXT_COMPACTION" {
            compactions.push(idx);
        } else if rec_type == "PLANNER_RESPONSE" {
            if let Some(calls) = obj.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let name = call
                        .get("name")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            call.get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(Value::as_str)
                        });
                    if let Some(n) = name.filter(|s| !s.is_empty()) {
                        *tool_counts.entry(n.to_string()).or_insert(0) += 1;
                    }
                    if let Some(args) = call.get("arguments").and_then(Value::as_object) {
                        let p = args
                            .get("Path")
                            .and_then(Value::as_str)
                            .or_else(|| args.get("path").and_then(Value::as_str));
                        if let Some(path_str) = p.filter(|s| !s.is_empty()) {
                            if seen_files.insert(path_str.to_string()) {
                                files.push(path_str.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut top_tools: Vec<ToolUsageCount> = tool_counts
        .into_iter()
        .map(|(name, count)| ToolUsageCount { name, count })
        .collect();
    top_tools.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    top_tools.truncate(12);

    let active_files = if files.len() > 15 {
        files.split_off(files.len() - 15)
    } else {
        files
    };

    (compactions, top_tools, active_files)
}

fn find_child_conversations(parent_id: &str, root_dir: &Path) -> Vec<String> {
    let mut children: HashSet<String> = HashSet::new();
    let members_path = root_dir
        .join("brain")
        .join(parent_id)
        .join(".system_generated")
        .join("swarm")
        .join("members.json");

    if let Ok(bytes) = fs::read(&members_path) {
        if let Ok(obj) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(arr) = obj.get("members").and_then(Value::as_array) {
                for m in arr {
                    if let Some(cid) = m.get("conversation_id").and_then(Value::as_str) {
                        if !cid.is_empty() && cid != parent_id {
                            children.insert(cid.to_string());
                        }
                    }
                }
            } else if let Some(map) = obj.get("members").and_then(Value::as_object) {
                for m in map.values() {
                    if let Some(cid) = m.get("conversation_id").and_then(Value::as_str) {
                        if !cid.is_empty() && cid != parent_id {
                            children.insert(cid.to_string());
                        }
                    }
                }
            }
        }
    }

    let mut out: Vec<String> = children.into_iter().collect();
    out.sort();
    out
}

fn compute_fingerprint(db_path: &Path, transcript_path: &Path) -> FileFingerprint {
    let mut wal_os: OsString = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);

    let (db_size, db_mtime_ms) = stat_file(db_path);
    let (wal_size, wal_mtime_ms) = stat_file(&wal_path);
    let (transcript_size, transcript_mtime_ms) = stat_file(transcript_path);

    FileFingerprint {
        db_size,
        db_mtime_ms,
        wal_size,
        wal_mtime_ms,
        transcript_size,
        transcript_mtime_ms,
    }
}

fn stat_file(path: &Path) -> (u64, i64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let size = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    (size, mtime_ms)
}

fn match_attribution_span(ts_ms: i64, spans: &[AttributionSpan]) -> Option<String> {
    spans
        .iter()
        .find(|span| ts_ms >= span.start_ms && ts_ms <= span.end_ms)
        .map(|span| span.account_id.clone())
}

fn normalize_epoch_ms(raw: i64) -> i64 {
    if raw > 10_000_000_000 {
        raw
    } else {
        raw.saturating_mul(1000)
    }
}

fn json_u64(val: Option<&Value>) -> Option<u64> {
    let v = val?;
    if let Some(u) = v.as_u64() {
        return Some(u);
    }
    if let Some(i) = v.as_i64() {
        return (i >= 0).then_some(i as u64);
    }
    v.as_f64()
        .filter(|f| f.is_finite() && *f >= 0.0)
        .map(|f| f as u64)
}

fn unescape_pbtxt(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::paths::DataPaths;
    use antigravity_core::protobuf::wire::{
        encode_bytes_field, encode_duration, encode_string_field, encode_timestamp,
        encode_varint_field,
    };
    use uuid::Uuid;

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("agv-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_token_usage_helpers() {
        let ws1 = TokenUsageScanner::parse_workspace_info(Some(
            r#"["file:///Users/zhangqh/develop/project/antigravity-view"]"#,
        ));
        assert_eq!(ws1.0, "antigravity-view");
        assert_eq!(ws1.1, "/Users/zhangqh/develop/project/antigravity-view");

        let ws_pct = TokenUsageScanner::parse_workspace_info(Some(
            r#"["file:///Users/test/My%20Project"]"#,
        ));
        assert_eq!(ws_pct.0, "My Project");
        assert_eq!(ws_pct.1, "/Users/test/My Project");

        let ws_empty = TokenUsageScanner::parse_workspace_info(None);
        assert_eq!(ws_empty.0, "未关联工作区");
        assert_eq!(ws_empty.1, "");

        assert_eq!(TokenPricing::display_name("gemini-4-neon"), "Gemini 4 Neon");
        assert_eq!(
            TokenPricing::display_name("gemini-4-hydrogen-high"),
            "Gemini 4 Hydrogen (High)"
        );
        assert_eq!(TokenPricing::provider_name("gemini-4-neon"), "Google / Gemini");
        assert_eq!(
            TokenPricing::provider_name("claude-sonnet-4-6"),
            "Anthropic / Claude"
        );

        let call = TokenCallRecord {
            id: "c1-1".to_string(),
            conversation_id: "c1".to_string(),
            conversation_title: "Test".to_string(),
            session_type: ConversationSessionType::Main,
            source_kind: "desktop".to_string(),
            workspace_name: String::new(),
            workspace_path: String::new(),
            step_index: 1,
            timestamp_ms: 1_700_000_000_000,
            model_id: "gemini-4-neon".to_string(),
            exact: TokenTotals {
                input_tokens: 5_000,
                output_tokens: 1_000,
                thinking_tokens: 200,
                cache_read_tokens: 195_000,
                cache_write_tokens: 0,
            },
            estimated_output_tokens: 0,
            cost_usd: 0.0,
            cache_savings_usd: 0.0,
            ttft_seconds: None,
        };
        assert!((call.cache_hit_rate() - 0.975).abs() < 0.0001);
    }

    #[tokio::test]
    async fn scans_sqlite_pbtxt_swarm_dedup_estimated_and_transcript_fallback() {
        let app_root = make_temp_dir("scanner-app");
        let data_root = make_temp_dir("scanner-data");
        fs::create_dir_all(data_root.join("conversations")).unwrap();
        fs::create_dir_all(data_root.join("annotations")).unwrap();
        fs::create_dir_all(
            data_root
                .join("brain")
                .join("conv-main")
                .join(".system_generated")
                .join("logs"),
        )
        .unwrap();
        fs::create_dir_all(
            data_root
                .join("brain")
                .join("conv-main")
                .join(".system_generated")
                .join("swarm"),
        )
        .unwrap();
        fs::create_dir_all(
            data_root
                .join("brain")
                .join("conv-jsonl")
                .join(".system_generated")
                .join("logs"),
        )
        .unwrap();

        // 1. Legacy conversation_summaries.db (without nesting_depth column)
        {
            let conn = Connection::open(data_root.join("conversation_summaries.db")).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    step_count INTEGER,
                    last_modified_time INTEGER,
                    workspace_uris TEXT,
                    parent_conversation_id TEXT
                );
                CREATE TABLE conversation_parents (
                    conversation_id TEXT PRIMARY KEY,
                    parent_id TEXT
                );
                INSERT INTO conversation_summaries VALUES
                    ('conv-main', 'DB Title', 4, 1790000000, '["file:///Users/dev/demo-repo"]', NULL),
                    ('conv-swarm', 'Swarm Task', 2, 1790000100, '["file:///Users/dev/demo-repo"]', NULL),
                    ('conv-jsonl', 'Transcript Only', 1, 1790000200, NULL, NULL);
                "#,
            )
            .unwrap();
        }

        // 2. Annotation pbtxt overriding title
        fs::write(
            data_root.join("annotations").join("conv-main.pbtxt"),
            r#"title: "Annotated \"Main\" Title"
last_user_view_time { seconds: 1790000500 }"#,
        )
        .unwrap();

        // 3. conv-main.db: exact usage + duplicate message_id + heuristic fallback step + gen_metadata
        {
            let conn = Connection::open(data_root.join("conversations").join("conv-main.db")).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB);
                CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, metadata BLOB, step_payload BLOB);
                CREATE TABLE gen_metadata (id INTEGER PRIMARY KEY, data BLOB);
                "#,
            )
            .unwrap();

            // Step 0 timestamp
            let mut s0_meta = Vec::new();
            encode_bytes_field(1, &encode_timestamp(1_790_000_000, 0), &mut s0_meta);
            conn.execute(
                "INSERT INTO steps (idx, step_type, metadata, step_payload) VALUES (0, 1, ?1, X'00')",
                params![s0_meta],
            )
            .unwrap();

            // Step 1: exact usage with message_id="dup-1" and missing model_enum (resolved via gen_metadata)
            let mut u1 = Vec::new();
            encode_varint_field(2, 1000, &mut u1);
            encode_varint_field(10, 200, &mut u1);
            encode_varint_field(9, 100, &mut u1);
            encode_varint_field(5, 5000, &mut u1);
            encode_string_field(7, "dup-1", &mut u1);

            let mut s1_meta = Vec::new();
            encode_bytes_field(1, &encode_timestamp(1_790_000_010, 0), &mut s1_meta);
            encode_bytes_field(9, &u1, &mut s1_meta);
            conn.execute(
                "INSERT INTO steps (idx, step_type, metadata, step_payload) VALUES (1, 15, ?1, X'0102')",
                params![s1_meta],
            )
            .unwrap();

            // Step 2: duplicate message_id="dup-1" -> must be deduped!
            conn.execute(
                "INSERT INTO steps (idx, step_type, metadata, step_payload) VALUES (2, 15, ?1, X'0102')",
                params![s1_meta],
            )
            .unwrap();

            // Step 3: no usage -> heuristic estimated_output_tokens = (40 + 3) / 4 = 10, exact = None
            let mut s3_meta = Vec::new();
            encode_bytes_field(1, &encode_timestamp(1_790_000_020, 0), &mut s3_meta);
            encode_varint_field(11, 1600, &mut s3_meta); // gemini-4-neon
            let payload40 = vec![b'x'; 40];
            conn.execute(
                "INSERT INTO steps (idx, step_type, metadata, step_payload) VALUES (3, 15, ?1, ?2)",
                params![s3_meta, payload40],
            )
            .unwrap();

            // gen_metadata for step 1 -> model_enum 1600 + ttft 0.75s
            let mut inner = Vec::new();
            encode_varint_field(3, 1600, &mut inner);
            encode_bytes_field(11, &encode_duration(0, 750_000_000), &mut inner);
            let mut gen = Vec::new();
            encode_bytes_field(1, &inner, &mut gen);
            encode_varint_field(2, 1, &mut gen);
            conn.execute("INSERT INTO gen_metadata (id, data) VALUES (1, ?1)", params![gen])
                .unwrap();
        }

        // 4. conv-swarm.db marked as Native swarm worker
        {
            let conn = Connection::open(data_root.join("conversations").join("conv-swarm.db")).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB);
                CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, metadata BLOB, step_payload BLOB);
                INSERT INTO trajectory_metadata_blob VALUES ('main', CAST('prefix Native swarm worker suffix' AS BLOB));
                "#,
            )
            .unwrap();
        }

        // 5. conv-main transcript + swarm members.json for audit
        fs::write(
            data_root
                .join("brain")
                .join("conv-main")
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl"),
            concat!(
                r#"{"type":"CHECKPOINT","step_index":2}"#, "\n",
                r#"{"type":"PLANNER_RESPONSE","step_index":3,"tool_calls":[{"name":"read_file","arguments":{"path":"/src/main.rs"}},{"name":"read_file","arguments":{"Path":"/src/lib.rs"}}]}"#, "\n"
            ),
        )
        .unwrap();
        fs::write(
            data_root
                .join("brain")
                .join("conv-main")
                .join(".system_generated")
                .join("swarm")
                .join("members.json"),
            r#"{"members":[{"conversation_id":"conv-swarm"},{"conversation_id":"conv-main"}]}"#,
        )
        .unwrap();

        // 6. conv-jsonl transcript.jsonl fallback
        fs::write(
            data_root
                .join("brain")
                .join("conv-jsonl")
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","step_index":0,"model":"claude-sonnet-4-6","created_at":"2026-11-01T10:00:00Z","input_tokens":500,"output_tokens":100,"thinking_tokens":50,"cache_read_tokens":2000}"#,
        )
        .unwrap();

        let paths = DataPaths::new(&app_root, None);
        let cfg_store = Arc::new(ConfigStore::new(paths.clone()));
        cfg_store
            .update(|c| {
                c.custom_antigravity_data_dir = data_root.to_string_lossy().into_owned();
            })
            .unwrap();
        let qhist = Arc::new(QuotaHistoryStore::new(&paths).unwrap());
        let acc_store = Arc::new(AccountStore::new(paths, None).unwrap());

        let scanner = TokenUsageScanner::new(cfg_store, qhist, acc_store);
        let spans = vec![AttributionSpan {
            account_id: "acc-1".to_string(),
            email: "a@example.com".to_string(),
            pid: 42,
            start_ms: 1_789_999_000_000,
            end_ms: 1_790_001_000_000,
        }];

        let snap = scanner.scan(true, spans.clone()).await;
        assert_eq!(snap.conversations.len(), 3);

        let main_conv = snap
            .conversations
            .iter()
            .find(|c| c.id == "conv-main")
            .expect("conv-main present");
        assert_eq!(main_conv.title, "Annotated \"Main\" Title");
        assert_eq!(main_conv.session_type, ConversationSessionType::Main);
        assert_eq!(main_conv.workspace_name, "demo-repo");
        assert_eq!(main_conv.attributed_account_id.as_deref(), Some("acc-1"));
        // Step 2 deduped -> only step 1 (exact) + step 3 (estimated) = 2 calls
        assert_eq!(main_conv.call_count, 2);
        assert_eq!(main_conv.exact.input_tokens, 1000);
        assert_eq!(main_conv.exact.output_tokens, 200);
        assert_eq!(main_conv.exact.thinking_tokens, 100);
        assert_eq!(main_conv.exact.cache_read_tokens, 5000);
        // Heuristic estimated tokens NEVER mixed into exact!
        assert_eq!(main_conv.estimated_output_tokens, 10);

        let swarm_conv = snap
            .conversations
            .iter()
            .find(|c| c.id == "conv-swarm")
            .unwrap();
        assert!(swarm_conv.is_swarm_worker);
        assert_eq!(swarm_conv.session_type, ConversationSessionType::Subagent);

        let jsonl_conv = snap
            .conversations
            .iter()
            .find(|c| c.id == "conv-jsonl")
            .unwrap();
        assert_eq!(jsonl_conv.exact.input_tokens, 500);
        assert_eq!(jsonl_conv.primary_model_id, "claude-sonnet-4-6");

        // Coalesced scan returns cached snapshot immediately
        let snap2 = scanner.scan(false, spans).await;
        assert_eq!(snap2.scanned_at_ms, snap.scanned_at_ms);

        // Conversation audit
        let audit = scanner.load_conversation_audit("conv-main");
        assert_eq!(audit.turns.len(), 2);
        assert_eq!(audit.peak_context_tokens, 6000); // 1000 + 5000
        assert_eq!(audit.compaction_step_indices, vec![2]);
        assert_eq!(audit.top_tools.len(), 1);
        assert_eq!(audit.top_tools[0].name, "read_file");
        assert_eq!(audit.top_tools[0].count, 2);
        assert_eq!(audit.active_files, vec!["/src/main.rs", "/src/lib.rs"]);
        assert_eq!(audit.child_conversation_ids, vec!["conv-swarm"]);

        let _ = fs::remove_dir_all(&app_root);
        let _ = fs::remove_dir_all(&data_root);
    }
}
