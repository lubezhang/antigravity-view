//! Wakeup rules (`wakeup_tasks.rules.json`), transactional anti-reentry state
//! (`antigravity_wakeup_state.sqlite`), wakeup/verification/switch histories,
//! and Gemini speed test history (`gemini_speedtest_history.json`).

use std::collections::HashSet;
use std::fs;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::crypto::{to_pretty_sorted_json, write_atomic};
use crate::error::CoreResult;
use crate::models::{
    GeminiSpeedTestReport, SwitchHistoryEntry, VerificationBatchRecord, WakeupHistoryRecord,
    WakeupRulesDocument, WakeupTaskRuntimeState, WakeupVerificationState,
};
use crate::paths::DataPaths;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

/// Manages `wakeup_tasks.rules.json` (optimistic `rules_revision`),
/// `antigravity_wakeup_state.sqlite` (transactional `claim`/`finish`),
/// `antigravity_wakeup_history.json` (max 100), `wakeup_verification_state.json` (max 100 batches),
/// and `antigravity_switch_history.json` (max 200).
pub struct WakeupAndHistoryStore {
    paths: DataPaths,
    db: SqliteDatabase,
    io_lock: Mutex<()>,
}

impl std::fmt::Debug for WakeupAndHistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WakeupAndHistoryStore")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl WakeupAndHistoryStore {
    pub const DEFAULT_MIN_CLAIM_GAP_SECONDS: i64 = 55;
    pub const MAX_WAKEUP_HISTORY: usize = 100;
    pub const MAX_VERIFICATION_BATCHES: usize = 100;
    pub const MAX_SWITCH_HISTORY: usize = 200;

    pub fn new(paths: DataPaths) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let db = SqliteDatabase::open(
            paths.wakeup_state_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 100,
                enable_wal: false,
                foreign_keys: false,
                permissions: Some(0o600),
            },
        )?;

        db.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS task_runtime (
                task_id TEXT PRIMARY KEY,
                last_run_at INTEGER,
                last_claim_at INTEGER,
                reset TEXT
            );
            CREATE TABLE IF NOT EXISTS migration (
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                stamp TEXT NOT NULL,
                cursor TEXT NOT NULL,
                complete INTEGER NOT NULL
            );
            PRAGMA user_version = 1;
            "#,
        )?;

        Ok(Self {
            paths,
            db,
            io_lock: Mutex::new(()),
        })
    }

    // MARK: - Wakeup Rules

    pub fn load_rules(&self) -> WakeupRulesDocument {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        fs::read(self.paths.wakeup_rules_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<WakeupRulesDocument>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_rules(&self, doc: &WakeupRulesDocument) -> CoreResult<WakeupRulesDocument> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = doc.clone();
        next.rules_revision += 1;
        let data = to_pretty_sorted_json(&next)?;
        write_atomic(&data, &self.paths.wakeup_rules_file(), 0o600, true)?;
        Ok(next)
    }

    // MARK: - Transactional Claim / Finish (anti-reentry)

    /// Attempt to claim execution of `task_id` using `BEGIN IMMEDIATE`.
    /// Returns `false` if claimed or completed within `min_gap_seconds` (default 55s).
    pub fn claim(&self, task_id: &str, now_sec: i64, min_gap_seconds: i64) -> CoreResult<bool> {
        self.db.transaction_immediate(|tx| {
            let existing: Option<(Option<i64>, Option<i64>)> = tx
                .query_row(
                    "SELECT last_run_at, last_claim_at FROM task_runtime WHERE task_id = ?1",
                    params![task_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;

            if let Some((last_run, last_claim)) = existing {
                if let Some(lc) = last_claim {
                    if now_sec - lc < min_gap_seconds {
                        return Ok(false);
                    }
                }
                if let Some(lr) = last_run {
                    if now_sec - lr < min_gap_seconds {
                        return Ok(false);
                    }
                }
                tx.execute(
                    "UPDATE task_runtime SET last_claim_at = ?1 WHERE task_id = ?2",
                    params![now_sec, task_id],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset) \
                     VALUES (?1, NULL, ?2, NULL)",
                    params![task_id, now_sec],
                )?;
            }

            Ok(true)
        })
    }

    /// Convenience helper calling [`Self::claim`] with current UTC time and default 55s gap.
    pub fn claim_now(&self, task_id: &str) -> CoreResult<bool> {
        self.claim(
            task_id,
            Utc::now().timestamp(),
            Self::DEFAULT_MIN_CLAIM_GAP_SECONDS,
        )
    }

    pub fn finish(
        &self,
        task_id: &str,
        now_sec: i64,
        reset_boundary_json: Option<&str>,
    ) -> CoreResult<()> {
        self.db.transaction_immediate(|tx| {
            if let Some(reset_json) = reset_boundary_json {
                tx.execute(
                    "INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(task_id) DO UPDATE SET last_run_at = excluded.last_run_at, reset = excluded.reset",
                    params![task_id, now_sec, now_sec, reset_json],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset) \
                     VALUES (?1, ?2, ?3, NULL) \
                     ON CONFLICT(task_id) DO UPDATE SET last_run_at = excluded.last_run_at",
                    params![task_id, now_sec, now_sec],
                )?;
            }
            Ok(())
        })
    }

    pub fn load_runtime_state(&self, task_id: &str) -> Option<WakeupTaskRuntimeState> {
        self.db
            .with_conn(|conn| {
                let row = conn
                    .query_row(
                        "SELECT task_id, last_run_at, last_claim_at, reset FROM task_runtime WHERE task_id = ?1",
                        params![task_id],
                        |r| {
                            Ok(WakeupTaskRuntimeState {
                                task_id: r.get::<_, Option<String>>(0)?.unwrap_or_else(|| task_id.to_string()),
                                last_run_at: r.get(1)?,
                                last_claim_at: r.get(2)?,
                                reset_boundary_json: r.get(3)?,
                            })
                        },
                    )
                    .optional()?;
                Ok(row)
            })
            .ok()
            .flatten()
    }

    // MARK: - Wakeup History (max 100)

    pub fn load_wakeup_history(&self) -> Vec<WakeupHistoryRecord> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_wakeup_history_unlocked()
    }

    pub fn append_wakeup_history(&self, record: WakeupHistoryRecord) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.read_wakeup_history_unlocked();
        list.insert(0, record);
        list.truncate(Self::MAX_WAKEUP_HISTORY);
        let data = to_pretty_sorted_json(&list)?;
        write_atomic(&data, &self.paths.wakeup_history_file(), 0o600, false)?;
        Ok(())
    }

    pub fn clear_wakeup_history(&self) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        write_atomic(b"[]", &self.paths.wakeup_history_file(), 0o600, false)?;
        Ok(())
    }

    fn read_wakeup_history_unlocked(&self) -> Vec<WakeupHistoryRecord> {
        fs::read(self.paths.wakeup_history_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<WakeupHistoryRecord>>(&bytes).ok())
            .unwrap_or_default()
    }

    // MARK: - Verification State (max 100 batches)

    pub fn load_verification_state(&self) -> WakeupVerificationState {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_verification_state_unlocked()
    }

    pub fn record_verification_batch(&self, batch: VerificationBatchRecord) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.read_verification_state_unlocked();
        for res in &batch.results {
            state
                .latest_by_account
                .insert(res.account_id.clone(), res.clone());
        }
        state.batches.insert(0, batch);
        state.batches.truncate(Self::MAX_VERIFICATION_BATCHES);
        let data = to_pretty_sorted_json(&state)?;
        write_atomic(&data, &self.paths.wakeup_verification_file(), 0o600, true)?;
        Ok(())
    }

    pub fn delete_verification_batches(&self, ids: &HashSet<String>) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.read_verification_state_unlocked();
        state.batches.retain(|b| !ids.contains(&b.id));
        let data = to_pretty_sorted_json(&state)?;
        write_atomic(&data, &self.paths.wakeup_verification_file(), 0o600, true)?;
        Ok(())
    }

    fn read_verification_state_unlocked(&self) -> WakeupVerificationState {
        fs::read(self.paths.wakeup_verification_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<WakeupVerificationState>(&bytes).ok())
            .unwrap_or_default()
    }

    // MARK: - Switch History (max 200)

    pub fn load_switch_history(&self) -> Vec<SwitchHistoryEntry> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_switch_history_unlocked()
    }

    pub fn append_switch_history(&self, entry: SwitchHistoryEntry) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.read_switch_history_unlocked();
        list.insert(0, entry);
        list.truncate(Self::MAX_SWITCH_HISTORY);
        let data = to_pretty_sorted_json(&list)?;
        write_atomic(&data, &self.paths.switch_history_file(), 0o600, false)?;
        Ok(())
    }

    pub fn clear_switch_history(&self) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        write_atomic(b"[]", &self.paths.switch_history_file(), 0o600, false)?;
        Ok(())
    }

    fn read_switch_history_unlocked(&self) -> Vec<SwitchHistoryEntry> {
        fs::read(self.paths.switch_history_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<SwitchHistoryEntry>>(&bytes).ok())
            .unwrap_or_default()
    }
}

/// Persistent history for Gemini model speed test reports (default cap 50, atomic `0o600` writes).
pub struct SpeedTestHistoryStore {
    paths: DataPaths,
    max_entries: usize,
    lock: Mutex<()>,
}

impl std::fmt::Debug for SpeedTestHistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpeedTestHistoryStore")
            .field("root_dir", &self.paths.root_dir)
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

impl SpeedTestHistoryStore {
    pub const DEFAULT_MAX_ENTRIES: usize = 50;

    pub fn new(paths: DataPaths, max_entries: usize) -> Self {
        Self {
            paths,
            max_entries: max_entries.max(1),
            lock: Mutex::new(()),
        }
    }

    pub fn with_default_limit(paths: DataPaths) -> Self {
        Self::new(paths, Self::DEFAULT_MAX_ENTRIES)
    }

    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn load_all(&self) -> Vec<GeminiSpeedTestReport> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_unlocked()
    }

    pub fn append(&self, report: GeminiSpeedTestReport) -> CoreResult<Vec<GeminiSpeedTestReport>> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.read_unlocked();
        list.retain(|r| r.id != report.id);
        list.insert(0, report);
        list.truncate(self.max_entries);
        self.write_unlocked(&list)?;
        Ok(list)
    }

    pub fn delete(&self, id: &str) -> CoreResult<Vec<GeminiSpeedTestReport>> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.read_unlocked();
        list.retain(|r| r.id != id);
        self.write_unlocked(&list)?;
        Ok(list)
    }

    pub fn clear(&self) -> CoreResult<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.write_unlocked(&[])
    }

    fn read_unlocked(&self) -> Vec<GeminiSpeedTestReport> {
        let mut list = fs::read(self.paths.speed_test_history_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<GeminiSpeedTestReport>>(&bytes).ok())
            .unwrap_or_default();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        list
    }

    fn write_unlocked(&self, list: &[GeminiSpeedTestReport]) -> CoreResult<()> {
        let data = to_pretty_sorted_json(list)?;
        write_atomic(&data, &self.paths.speed_test_history_file(), 0o600, false)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        AntigravityLaunchClient, EnvironmentGateResult, GeminiSpeedTestConfig,
        GeminiSpeedTestScorer, WakeupTaskRule, WakeupTransportMode,
    };
    use uuid::Uuid;

    #[test]
    fn wakeup_rules_claim_finish_and_history_caps() {
        let dir = std::env::temp_dir().join(format!("agv-wakeup-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        let store = WakeupAndHistoryStore::new(paths.clone()).unwrap();

        // Rules revision increments
        let mut doc = store.load_rules();
        assert_eq!(doc.rules_revision, 1);
        doc.tasks.push(WakeupTaskRule::new("Morning"));
        let saved = store.save_rules(&doc).unwrap();
        assert_eq!(saved.rules_revision, 2);
        assert_eq!(store.load_rules().rules_revision, 2);

        // Claim anti-reentry with 55s gap
        assert!(store.claim("task-1", 1000, 55).unwrap());
        assert!(!store.claim("task-1", 1054, 55).unwrap());
        assert!(store.claim("task-1", 1055, 55).unwrap());

        store
            .finish("task-1", 1060, Some(r#"{"boundary":"2026-12-20"}"#))
            .unwrap();
        let rt = store.load_runtime_state("task-1").unwrap();
        assert_eq!(rt.last_run_at, Some(1060));
        assert_eq!(
            rt.reset_boundary_json.as_deref(),
            Some(r#"{"boundary":"2026-12-20"}"#)
        );
        // After finish at 1060, claim within 55s is blocked
        assert!(!store.claim("task-1", 1100, 55).unwrap());

        // History cap checks
        for i in 0..105 {
            store
                .append_wakeup_history(WakeupHistoryRecord {
                    id: format!("w-{i}"),
                    task_id: Some("task-1".into()),
                    task_name: "Morning".into(),
                    account_id: "acc-1".into(),
                    email: "a@b.com".into(),
                    model: "gemini-3.8-flash".into(),
                    transport: WakeupTransportMode::Acp,
                    status: "success".into(),
                    reply_preview: None,
                    error_message: None,
                    duration_ms: 10,
                    timestamp: 1000 + i,
                })
                .unwrap();
        }
        assert_eq!(store.load_wakeup_history().len(), 100);
        assert_eq!(store.load_wakeup_history()[0].id, "w-104");

        for i in 0..205 {
            let mut entry = SwitchHistoryEntry::new(
                "acc-1",
                "a@b.com",
                AntigravityLaunchClient::Antigravity,
                "manual",
                "ui",
                true,
            );
            entry.id = format!("s-{i}");
            store.append_switch_history(entry).unwrap();
        }
        assert_eq!(store.load_switch_history().len(), 200);
        assert_eq!(store.load_switch_history()[0].id, "s-204");

        // Speed test store cap 50
        let speed_store = SpeedTestHistoryStore::with_default_limit(paths);
        for i in 0..55 {
            let mut report = GeminiSpeedTestScorer::evaluate(
                GeminiSpeedTestConfig::default(),
                EnvironmentGateResult::default(),
                vec![],
                1.0,
            );
            report.id = format!("st-{i}");
            report.created_at = 2000 + i;
            speed_store.append(report).unwrap();
        }
        let all = speed_store.load_all();
        assert_eq!(all.len(), 50);
        assert_eq!(all[0].id, "st-54");

        let _ = fs::remove_dir_all(&dir);
    }
}
