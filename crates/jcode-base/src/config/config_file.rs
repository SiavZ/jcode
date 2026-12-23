//! Purpose: Load configuration snapshots and compose strict preference updates, trust decisions and migrations.
//! Invariants: Targeted writers read disk under a stable writer lock without environment overrides; explicit snapshot saves retain whole-config replacement semantics.
//! Outbound module/file tree:
//! crates/jcode-base/src/config/config_file.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/config/config_hotkeys.rs
//! ├── crates/jcode-base/src/config/config_migrations.rs
//! ├── crates/jcode-base/src/config/config_preference_tests.rs
//! ├── crates/jcode-base/src/config/config_preferences.rs
//! ├── crates/jcode-base/src/config/config_transaction.rs
//! ├── crates/jcode-base/src/config/config_trust.rs
//! ├── crates/jcode-base/src/config/role_transaction_tests.rs
//! ├── crates/jcode-base/src/config/trust_tests.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: anyhow [runtime]
//! ├── external: std [runtime]
//! └── external: toml [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/config/config_file.rs
//! ├── crates/jcode-app-core/src/tool/browser.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/config/cache.rs
//! ├── crates/jcode-base/src/config/config_hotkeys.rs
//! ├── crates/jcode-base/src/config/config_migrations.rs
//! ├── crates/jcode-base/src/config/config_preference_tests.rs
//! ├── crates/jcode-base/src/config/config_preferences.rs
//! ├── crates/jcode-base/src/config/config_transaction.rs
//! ├── crates/jcode-base/src/config/config_trust.rs
//! ├── crates/jcode-base/src/config/default_file.rs
//! ├── crates/jcode-base/src/config/display_summary.rs
//! ├── crates/jcode-base/src/config/role_transaction_tests.rs
//! ├── crates/jcode-base/src/config/trust_tests.rs
//! ├── crates/jcode-base/src/config_color_tests.rs
//! ├── crates/jcode-base/src/config_latex_tests.rs
//! ├── crates/jcode-base/src/config_tests.rs
//! ├── crates/jcode-base/src/config_tests/default_provider.rs
//! ├── crates/jcode-base/src/config_tests/persistence.rs
//! ├── crates/jcode-base/src/config_tests/reload.rs
//! ├── crates/jcode-base/src/config_tests_additional_tests.rs
//! ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
//! ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
//! └── crates/jcode-tui/src/tui/session_picker/loading/tests/external.rs
use super::*;
use crate::storage::jcode_dir;
use std::path::PathBuf;
#[path = "config_hotkeys.rs"]
mod hotkeys;
#[path = "config_migrations.rs"]
mod migrations;
#[path = "config_preferences.rs"]
mod preferences;
#[path = "config_transaction.rs"]
mod transaction;
#[path = "config_trust.rs"]
mod trust;

/// A config read-modify-write that holds the writer lock until dropped.
pub(crate) struct LockedConfig(transaction::ConfigUpdate);

impl LockedConfig {
    /// Write only the changed fields, preserving comments and unknown keys.
    pub(crate) fn save(&self) -> anyhow::Result<()> {
        self.0.save()
    }
}

impl std::ops::Deref for LockedConfig {
    type Target = Config;
    fn deref(&self) -> &Config {
        &self.0
    }
}

impl std::ops::DerefMut for LockedConfig {
    fn deref_mut(&mut self) -> &mut Config {
        &mut self.0
    }
}

type TrustedExternalAuthKey = (Option<PathBuf>, [u8; 32], Option<String>);
type TrustedExternalAuthLists = std::sync::Arc<(Vec<String>, Vec<String>)>;
static TRUSTED_EXTERNAL_AUTH_MEMO: std::sync::Mutex<
    Option<(TrustedExternalAuthKey, TrustedExternalAuthLists)>,
> = std::sync::Mutex::new(None);

impl Config {
    pub fn path() -> Option<PathBuf> {
        jcode_dir()
            .ok()
            .map(|directory| directory.join("config.toml"))
    }

    pub fn load() -> Self {
        let mut config = Self::load_from_file().unwrap_or_default();
        if let Err(error) = Self::apply_global_agent_defaults(&mut config) {
            crate::logging::error(&format!("Failed to load shared agent defaults: {error}"));
        }
        config.apply_env_overrides();
        config
    }

    pub fn load_strict() -> anyhow::Result<Self> {
        let mut config = Self::load_from_file_strict()?.unwrap_or_default();
        Self::apply_global_agent_defaults(&mut config)?;
        config.apply_env_overrides();
        Ok(config)
    }

    /// Strict disk state under the writer lock, without transient environment overrides.
    fn load_for_update() -> anyhow::Result<transaction::ConfigUpdate> {
        transaction::ConfigUpdate::open(
            Self::path().ok_or_else(|| anyhow::anyhow!("No config path"))?,
        )
    }

    fn load_from_file() -> Option<Self> {
        match Self::load_from_file_strict() {
            Ok(config) => config,
            Err(error) => {
                crate::logging::error(&format!("Failed to parse config file: {error}"));
                None
            }
        }
    }

    fn load_from_file_strict() -> anyhow::Result<Option<Self>> {
        let Some(path) = Self::path() else {
            return Ok(None);
        };
        Self::load_from_path(&path)
    }

    /// Replace the complete snapshot, including defaults. For a single preference
    /// use its targeted setter so stale snapshots cannot overwrite unrelated edits.
    pub fn save(&self) -> anyhow::Result<()> {
        transaction::save_snapshot(
            Self::path().ok_or_else(|| anyhow::anyhow!("No config path"))?,
            self,
        )
    }

    /// Replace the raw file under the writer lock, preserving a config link.
    pub(super) fn replace_config_contents(path: PathBuf, content: &str) -> anyhow::Result<()> {
        transaction::replace_contents(path, content)
    }

    /// The file a save actually replaces: the config path, or its link target.
    pub(crate) fn write_target() -> anyhow::Result<PathBuf> {
        let path =
            std::path::absolute(Self::path().ok_or_else(|| anyhow::anyhow!("No config path"))?)?;
        transaction::write_target(&path)
    }

    /// Strict disk state held under the writer lock until the guard drops, for
    /// callers that must commit other files in the same transaction.
    pub(crate) fn lock_for_update() -> anyhow::Result<LockedConfig> {
        Ok(LockedConfig(Self::load_for_update()?))
    }

    pub fn invalidate_cache() {
        if let Ok(mut guard) = TRUSTED_EXTERNAL_AUTH_MEMO.lock() {
            *guard = None;
        }
        super::invalidate_config_cache();
    }

    pub fn set_agent_model_default(target: &str, model: Option<&str>) -> anyhow::Result<()> {
        let value = model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let mut config = transaction::ConfigUpdate::open(
            Self::global_path().ok_or_else(|| anyhow::anyhow!("No config path"))?,
        )?;
        match target {
            "swarm" => config.agents.swarm_model = value,
            "review" => config.autoreview.model = value,
            "judge" => config.autojudge.model = value,
            "memory" => config.agents.memory_model = value,
            "ambient" => config.ambient.model = value,
            other => anyhow::bail!("Unknown agent model target: {other}"),
        }
        config.save()
    }

    pub(crate) fn global_path() -> Option<PathBuf> {
        jcode_env::var_os("JCODE_GLOBAL_HOME")
            .map(PathBuf::from)
            .map(|home| home.join("config.toml"))
            .or_else(Self::path)
    }

    fn apply_global_agent_defaults(config: &mut Self) -> anyhow::Result<()> {
        let Some(home) = jcode_env::var_os("JCODE_GLOBAL_HOME") else {
            return Ok(());
        };
        let global = Self::load_from_path(&PathBuf::from(home).join("config.toml"))?;
        config.agents.swarm_model = global
            .as_ref()
            .and_then(|global| global.agents.swarm_model.clone());
        config.agents.memory_model = global
            .as_ref()
            .and_then(|global| global.agents.memory_model.clone());
        config.autoreview.model = global
            .as_ref()
            .and_then(|global| global.autoreview.model.clone());
        config.autojudge.model = global
            .as_ref()
            .and_then(|global| global.autojudge.model.clone());
        config.ambient.model = global
            .as_ref()
            .and_then(|global| global.ambient.model.clone());
        Ok(())
    }

    fn load_from_path(path: &std::path::Path) -> anyhow::Result<Option<Self>> {
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(anyhow::anyhow!(
                    "Failed to read config file {}: {error}",
                    path.display()
                ));
            }
        };
        let mut config = toml::from_str::<Self>(&content).map_err(|error| {
            anyhow::anyhow!("Failed to parse config file {}: {error}", path.display())
        })?;
        config.display.apply_legacy_compat();
        Ok(Some(config))
    }
}

#[cfg(test)]
#[path = "config_preference_tests.rs"]
mod issue_1056_tests;
#[cfg(test)]
#[path = "role_transaction_tests.rs"]
mod role_transaction_tests;
#[cfg(test)]
#[path = "trust_tests.rs"]
mod trust_tests;
