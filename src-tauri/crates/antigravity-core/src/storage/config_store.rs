//! Thread-safe `config.json` persistence with `0o600` permissions, `.bak` fallback,
//! and corruption quarantine.

use std::fs;
use std::sync::Mutex;

use crate::crypto::{quarantine_corrupted_file, to_pretty_sorted_json, write_atomic};
use crate::error::CoreResult;
use crate::models::AppConfig;
use crate::paths::DataPaths;
use crate::storage::append_path_extension;

/// Manages `config.json` with in-memory caching, atomic writes (`keep_backup = true`),
/// and automatic quarantine + `.bak` recovery on corruption.
pub struct ConfigStore {
    paths: DataPaths,
    cached: Mutex<Option<AppConfig>>,
}

impl std::fmt::Debug for ConfigStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigStore")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl ConfigStore {
    pub fn new(paths: DataPaths) -> Self {
        Self {
            paths,
            cached: Mutex::new(None),
        }
    }

    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    /// Load `AppConfig` from cache or disk, quarantining corrupted JSON and falling back to `.bak`.
    pub fn load(&self) -> AppConfig {
        let mut guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        self.load_locked(&mut guard)
    }

    /// Persist `config` atomically to `config.json` (`0o600`, `keep_backup = true`) and refresh cache.
    pub fn save(&self, config: &AppConfig) -> CoreResult<()> {
        let mut guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        self.save_locked(&mut guard, config)
    }

    /// Atomically load, mutate, and persist `AppConfig` under the store lock.
    pub fn update<F>(&self, mutate: F) -> CoreResult<AppConfig>
    where
        F: FnOnce(&mut AppConfig),
    {
        let mut guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        let mut current = self.load_locked(&mut guard);
        mutate(&mut current);
        self.save_locked(&mut guard, &current)?;
        Ok(current)
    }

    /// Clear the in-memory cached config so the next `load()` reads from disk.
    pub fn invalidate_cache(&self) {
        let mut guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    fn load_locked(&self, guard: &mut Option<AppConfig>) -> AppConfig {
        if let Some(cfg) = guard.as_ref() {
            return cfg.clone();
        }
        let config_path = self.paths.config_file();
        if !config_path.exists() {
            let def = AppConfig::default();
            *guard = Some(def.clone());
            return def;
        }
        match fs::read(&config_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppConfig>(&bytes).ok())
        {
            Some(decoded) => {
                *guard = Some(decoded.clone());
                decoded
            }
            None => {
                // Quarantine corrupted config & try .bak before resetting
                let _ = quarantine_corrupted_file(&config_path, 5);
                let bak_path = append_path_extension(&config_path, "bak");
                if let Some(recovered) = fs::read(&bak_path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<AppConfig>(&bytes).ok())
                {
                    *guard = Some(recovered.clone());
                    return recovered;
                }
                let def = AppConfig::default();
                *guard = Some(def.clone());
                def
            }
        }
    }

    fn save_locked(&self, guard: &mut Option<AppConfig>, config: &AppConfig) -> CoreResult<()> {
        self.paths.ensure_directories_exist()?;
        let data = to_pretty_sorted_json(config)?;
        write_atomic(&data, &self.paths.config_file(), 0o600, true)?;
        *guard = Some(config.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn save_load_and_recover_from_backup_on_corruption() {
        let dir = std::env::temp_dir().join(format!("agv-cfg-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        let store = ConfigStore::new(paths.clone());

        let updated = store
            .update(|cfg| {
                cfg.ws_port = 19900;
                cfg.language = "en".to_string();
            })
            .unwrap();
        assert_eq!(updated.ws_port, 19900);

        // Save a second time so .bak exists with ws_port = 19900
        store
            .update(|cfg| {
                cfg.ws_port = 19901;
            })
            .unwrap();

        // Corrupt primary config.json
        fs::write(paths.config_file(), b"{broken json").unwrap();
        store.invalidate_cache();

        let recovered = store.load();
        assert_eq!(recovered.ws_port, 19900);

        // Corrupted file was quarantined
        let has_quarantined = fs::read_dir(&paths.root_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("config.json.invalid-json.")
            });
        assert!(has_quarantined);

        let _ = fs::remove_dir_all(&dir);
    }
}
