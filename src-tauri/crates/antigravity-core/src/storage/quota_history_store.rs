//! Time-series quota observation history persisted in `platform-quota-history-v1.sqlite`
//! using `WAL=on` and `WITHOUT ROWID`.

use chrono::{DateTime, Utc};
use rusqlite::{params, types::Value as SqlValue};
use serde::{Deserialize, Serialize};

use crate::error::CoreResult;
use crate::models::{Account, ModelGroupSettings};
use crate::paths::DataPaths;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

/// Single quota observation data point stored in `quota_observations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaObservation {
    pub platform: String,
    pub account_id: String,
    pub account_created_at: i64,
    pub metric: String,
    pub label: String,
    /// UTC milliseconds since epoch.
    pub observed_at: i64,
    /// Clamped to `0..=100`.
    pub remaining: i32,
    /// Optional reset timestamp in UTC milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<i64>,
}

impl QuotaObservation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        platform: impl Into<String>,
        account_id: impl Into<String>,
        account_created_at: i64,
        metric: impl Into<String>,
        label: impl Into<String>,
        observed_at: i64,
        remaining: i32,
        reset_at: Option<i64>,
    ) -> Self {
        Self {
            platform: platform.into(),
            account_id: account_id.into(),
            account_created_at,
            metric: metric.into(),
            label: label.into(),
            observed_at,
            remaining: remaining.clamp(0, 100),
            reset_at,
        }
    }

    pub fn id(&self) -> String {
        format!("{}|{}|{}", self.account_id, self.metric, self.observed_at)
    }
}

/// Manages `platform-quota-history-v1.sqlite` (WAL + `WITHOUT ROWID`).
#[derive(Debug)]
pub struct QuotaHistoryStore {
    db: SqliteDatabase,
}

impl QuotaHistoryStore {
    pub const DEFAULT_PLATFORM: &'static str = "antigravity";
    pub const DEFAULT_QUERY_LIMIT: usize = 25_000;

    pub fn new(paths: &DataPaths) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let db = SqliteDatabase::open(
            paths.quota_history_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 500,
                enable_wal: true,
                foreign_keys: false,
                permissions: Some(0o600),
            },
        )?;

        db.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS quota_observations (
                platform TEXT NOT NULL,
                account_id TEXT NOT NULL,
                account_created_at INTEGER NOT NULL,
                metric TEXT NOT NULL,
                label TEXT NOT NULL,
                observed_at INTEGER NOT NULL,
                remaining INTEGER NOT NULL,
                reset_at INTEGER,
                PRIMARY KEY(platform, account_id, account_created_at, metric, observed_at)
            ) WITHOUT ROWID;
            "#,
        )?;

        Ok(Self { db })
    }

    /// Record all non-retired quota windows and models from `account` at `observed_at_ms`
    /// (defaults to current UTC milliseconds). Skips forbidden or missing quota.
    pub fn record(&self, account: &Account, observed_at_ms: Option<i64>) -> CoreResult<()> {
        let Some(quota) = account.quota.as_ref() else {
            return Ok(());
        };
        if quota.is_forbidden {
            return Ok(());
        }

        let ts_ms = observed_at_ms.unwrap_or_else(|| Utc::now().timestamp_millis());
        let mut points: Vec<QuotaObservation> = Vec::new();

        if let Some(groups) = quota.quota_summary_groups.as_ref() {
            for group in groups {
                for window in &group.windows {
                    if ModelGroupSettings::is_retired_model(&window.id) {
                        continue;
                    }
                    points.push(QuotaObservation::new(
                        Self::DEFAULT_PLATFORM,
                        account.id.clone(),
                        account.created_at,
                        Self::canonical_history_metric(&window.id),
                        format!("{} ({})", group.name, window.period),
                        ts_ms,
                        window.percentage,
                        Self::parse_rfc3339_ms(&window.reset_time),
                    ));
                }
            }
        }

        for model in &quota.models {
            if ModelGroupSettings::is_retired_model(&model.name) {
                continue;
            }
            let metric = Self::canonical_history_metric(&model.name);
            if !points.iter().any(|p| p.metric == metric) {
                points.push(QuotaObservation::new(
                    Self::DEFAULT_PLATFORM,
                    account.id.clone(),
                    account.created_at,
                    metric,
                    model
                        .display_name
                        .clone()
                        .unwrap_or_else(|| model.name.clone()),
                    ts_ms,
                    model.percentage,
                    Self::parse_rfc3339_ms(&model.reset_time),
                ));
            }
        }

        self.insert_batch(&points)
    }

    pub fn insert_batch(&self, observations: &[QuotaObservation]) -> CoreResult<()> {
        if observations.is_empty() {
            return Ok(());
        }
        self.db.transaction_immediate(|tx| {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO quota_observations \
                 (platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for obs in observations {
                stmt.execute(params![
                    obs.platform,
                    obs.account_id,
                    obs.account_created_at,
                    obs.metric,
                    obs.label,
                    obs.observed_at,
                    obs.remaining.clamp(0, 100) as i64,
                    obs.reset_at,
                ])?;
            }
            Ok(())
        })
    }

    pub fn query(
        &self,
        account_id: Option<&str>,
        metric: Option<&str>,
        since_ms: i64,
        until_ms: Option<i64>,
        limit: usize,
    ) -> CoreResult<Vec<QuotaObservation>> {
        let mut clauses: Vec<&'static str> = vec!["platform = 'antigravity'", "observed_at >= ?"];
        let mut bindings: Vec<SqlValue> = vec![SqlValue::Integer(since_ms)];

        if let Some(until) = until_ms {
            clauses.push("observed_at <= ?");
            bindings.push(SqlValue::Integer(until));
        }
        if let Some(acc_id) = account_id {
            clauses.push("account_id = ?");
            bindings.push(SqlValue::Text(acc_id.to_string()));
        }
        if let Some(m) = metric {
            clauses.push("metric = ?");
            bindings.push(SqlValue::Text(m.to_string()));
        }
        bindings.push(SqlValue::Integer(limit as i64));

        let sql = format!(
            "SELECT platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at \
             FROM quota_observations \
             WHERE {} \
             ORDER BY observed_at ASC \
             LIMIT ?",
            clauses.join(" AND ")
        );

        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(bindings.iter()), |row| {
                    let platform: Option<String> = row.get(0)?;
                    let account_id: Option<String> = row.get(1)?;
                    let account_created_at: i64 = row.get(2)?;
                    let metric: Option<String> = row.get(3)?;
                    let label: Option<String> = row.get(4)?;
                    let observed_at: i64 = row.get(5)?;
                    let remaining: i32 = row.get(6)?;
                    let reset_at: Option<i64> = row.get(7)?;
                    Ok(QuotaObservation::new(
                        platform.unwrap_or_else(|| Self::DEFAULT_PLATFORM.to_string()),
                        account_id.unwrap_or_default(),
                        account_created_at,
                        metric.unwrap_or_default(),
                        label.unwrap_or_default(),
                        observed_at,
                        remaining,
                        reset_at,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn available_metrics(&self, account_id: &str) -> CoreResult<Vec<(String, String)>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT metric, MAX(label) \
                 FROM quota_observations \
                 WHERE platform = 'antigravity' AND account_id = ?1 \
                 GROUP BY metric \
                 ORDER BY metric ASC",
            )?;
            let rows = stmt
                .query_map(params![account_id], |row| {
                    let metric: Option<String> = row.get(0)?;
                    let label: Option<String> = row.get(1)?;
                    Ok((metric.unwrap_or_default(), label.unwrap_or_default()))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Normalize raw window/model IDs to canonical history metric keys.
    pub fn canonical_history_metric(raw: &str) -> String {
        match raw.to_lowercase().as_str() {
            "gemini:weekly" | "gemini-weekly" => "gemini-weekly".to_string(),
            "gemini:5h" | "gemini-5h" => "gemini-5h".to_string(),
            "claude:weekly" | "3p-weekly" => "3p-weekly".to_string(),
            "claude:5h" | "3p-5h" => "3p-5h".to_string(),
            "carbon:weekly" | "gemini-carbon-wtu-weekly" => "carbon-weekly".to_string(),
            other => other.to_string(),
        }
    }

    /// Parse an RFC 3339 / ISO 8601 timestamp (with or without fractional seconds) into UTC milliseconds.
    pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        DateTime::parse_from_rfc3339(trimmed)
            .ok()
            .map(|dt| dt.timestamp_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelQuota, QuotaData, QuotaSummaryGroup, QuotaSummaryWindow};
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn records_normalizes_and_queries_observations() {
        let dir = std::env::temp_dir().join(format!("agv-qhist-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        let store = QuotaHistoryStore::new(&paths).unwrap();

        let mut acc = Account::new("hist@example.com");
        acc.quota = Some(QuotaData {
            models: vec![
                ModelQuota::new("gemini-3.1-pro-high", Some("Gemini Pro".into()), 80, "2026-12-20T00:00:00Z", None),
                ModelQuota::new("gemini-2.5-pro", None, 50, "", None), // retired -> skipped
            ],
            quota_summary_groups: Some(vec![
                QuotaSummaryGroup {
                    id: "gemini".into(),
                    name: "Gemini".into(),
                    models: vec![],
                    windows: vec![
                        QuotaSummaryWindow::new("gemini:weekly", "weekly", 75, "2026-12-21T00:00:00.500Z", None),
                        QuotaSummaryWindow::new("claude:5h", "5h", 40, "", None),
                        QuotaSummaryWindow::new("carbon:weekly", "weekly", 90, "", None),
                    ],
                },
            ]),
            ..QuotaData::default()
        });

        let ts_ms = 1_790_000_000_000i64;
        store.record(&acc, Some(ts_ms)).unwrap();

        let all = store
            .query(Some(&acc.id), None, ts_ms - 1000, Some(ts_ms + 1000), 100)
            .unwrap();
        assert_eq!(all.len(), 4);

        let metrics: Vec<String> = store
            .available_metrics(&acc.id)
            .unwrap()
            .into_iter()
            .map(|(m, _)| m)
            .collect();
        assert_eq!(
            metrics,
            vec!["3p-5h", "carbon-weekly", "gemini-3.1-pro-high", "gemini-weekly"]
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
