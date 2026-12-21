// Purpose: Register inline picker behavior and track selection history and favorites by route.
// Invariants: Fold old effort-specific keys into model rows and avoid local picker storage over SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cloud_resume_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_release.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_request.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/queued_picker_submission_tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── external: crossterm [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/filter_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_picker_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
// └── crates/jcode-tui/src/tui/app/tests/resume_selection_intent.rs
#[path = "inline_interactive_catalog_validation.rs"]
mod catalog_validation;
#[cfg(test)]
use catalog_validation::remote_catalog_api_method_is_safe;
use catalog_validation::remote_model_catalog_snapshot_is_safe;

#[path = "inline_interactive/cache_signature.rs"]
mod cache_signature;
use super::*;
#[path = "inline_interactive_model_options.rs"]
mod model_options;
#[path = "inline_interactive_model_picker.rs"]
mod model_picker;

#[cfg(test)]
use crate::provider::route_supports_reasoning_effort;
use crate::tui::session_picker::{self, OverlayAction, PickerResult, ResumeTarget, SessionPicker};
use crate::tui::{
    AccountPickerAction, InlineInteractiveState, PickerAction, PickerEntry, PickerKind,
    PickerOption,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

mod agent_models;
mod agent_routes;
mod helpers;
#[path = "inline_interactive/model_release.rs"]
mod model_release;
#[path = "inline_interactive/openers.rs"]
mod openers;
#[path = "inline_interactive/preview.rs"]
mod preview;
#[path = "inline_interactive/preview_request.rs"]
mod preview_request;
use helpers::{
    agent_model_default_summary, agent_model_target_label, agent_model_target_slug,
    catchup_candidates, catchup_queue_position, model_entry_base_name, model_entry_saved_spec,
    model_picker_provider_hint_from_model_spec, openrouter_route_model_id, picker_route_model_spec,
    picker_route_selection, save_agent_model_override,
};

pub(super) fn subagent_picker_model_spec(entry: &PickerEntry) -> String {
    model_entry_saved_spec(entry)
}

const REMOTE_MODEL_CATALOG_CACHE_FILE: &str = "remote_model_catalog_cache.json";
const REMOTE_MODEL_CATALOG_CACHE_VERSION: u8 = 3;
const REMOTE_MODEL_CATALOG_CACHE_MAX_AGE_SECS: u64 = 24 * 60 * 60;
const REMOTE_MODEL_CATALOG_CACHE_MAX_BYTES: u64 = 16 * 1024 * 1024;
const REMOTE_MODEL_CATALOG_MAX_ROUTES: usize = 10_000;
const REMOTE_MODEL_CATALOG_MAX_MODEL_BYTES: usize = 4 * 1024;
const REMOTE_MODEL_CATALOG_MAX_PROVIDER_BYTES: usize = 512;
const REMOTE_MODEL_CATALOG_MAX_DETAIL_BYTES: usize = 16 * 1024;
const MODEL_PICKER_USAGE_FILE: &str = "model_picker_usage.json";
const MODEL_PICKER_USAGE_VERSION: u8 = 1;
const MODEL_PICKER_FAVORITES_FILE: &str = "model_picker_favorites.json";
const MODEL_PICKER_FAVORITES_VERSION: u8 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RemoteModelCatalogCache {
    version: u8,
    #[serde(default)]
    origin: String,
    #[serde(flatten)]
    snapshot: jcode_provider_core::ModelCatalogSnapshot,
    observed_at_unix_secs: u64,
}

/// Result of applying an incoming remote model-catalog snapshot.
#[derive(Debug, Clone, Copy)]
pub(super) struct CatalogReplaceOutcome {
    /// Provider name/model identity changed (terminal title needs refresh).
    pub(super) provider_meta_changed: bool,
    /// Any catalog content changed. When false the snapshot was an exact
    /// duplicate and no cache invalidation, persistence, or redraw is needed.
    pub(super) catalog_changed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ModelPickerUsageEntry {
    count: u32,
    last_selected_unix_secs: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ModelPickerUsageStore {
    version: u8,
    selections: HashMap<String, ModelPickerUsageEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ModelPickerFavoritesStore {
    version: u8,
    favorites: HashSet<String>,
}

fn model_picker_usage_path() -> Option<std::path::PathBuf> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    crate::storage::app_config_dir()
        .ok()
        .map(|dir| dir.join(MODEL_PICKER_USAGE_FILE))
}

fn model_picker_favorites_path() -> Option<std::path::PathBuf> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    crate::storage::app_config_dir()
        .ok()
        .map(|dir| dir.join(MODEL_PICKER_FAVORITES_FILE))
}

#[path = "inline_interactive_placeholder_routes.rs"]
mod placeholder_routes;

mod route_matching;
use route_matching::*;
mod effort;
pub(crate) use effort::*;
mod provider_scopes;
pub(crate) use provider_scopes::*;
mod remote_catalog;
#[cfg(test)]
use remote_catalog::*;
mod accounts;
mod catalog_refresh;
mod confirm;
mod diagnostics;
mod effort_step;
mod entries;
mod favorites;
mod keys;
mod model_choice;
mod picker_cache;
mod preview_keys;
mod resume;
mod route_load;
mod session_actions;
mod session_load;

/// Usage and favorites key for a model row: model + route. The trailing field
/// once held the reasoning effort of per-effort rows, so it stays (empty) to
/// keep one key format, and older effort-keyed entries fold into it on load.
fn model_picker_usage_key(model_name: &str, route: &PickerOption) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}",
        model_name, route.provider, route.api_method
    )
}

/// Drop the effort field of a stored key (`model␟provider␟method␟effort`), so
/// history recorded for "model (high)" rows counts for the model's row.
fn model_picker_key_without_effort(key: &str) -> String {
    match key.rsplit_once('\u{1f}') {
        Some((route, _effort)) => format!("{route}\u{1f}"),
        None => key.to_string(),
    }
}

fn load_model_picker_usage_store() -> ModelPickerUsageStore {
    let Some(path) = model_picker_usage_path() else {
        return ModelPickerUsageStore::default();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return ModelPickerUsageStore::default();
    };
    let Ok(mut store) = serde_json::from_slice::<ModelPickerUsageStore>(&bytes) else {
        return ModelPickerUsageStore::default();
    };
    if store.version != MODEL_PICKER_USAGE_VERSION {
        return ModelPickerUsageStore::default();
    }
    store.selections.retain(|_, entry| entry.count > 0);
    fold_model_picker_usage_efforts(&mut store);
    store
}

fn fold_model_picker_usage_efforts(store: &mut ModelPickerUsageStore) {
    let mut folded: HashMap<String, ModelPickerUsageEntry> = HashMap::new();
    for (key, entry) in std::mem::take(&mut store.selections) {
        let merged = folded
            .entry(model_picker_key_without_effort(&key))
            .or_default();
        merged.count = merged.count.saturating_add(entry.count);
        merged.last_selected_unix_secs = merged
            .last_selected_unix_secs
            .max(entry.last_selected_unix_secs);
    }
    store.selections = folded;
}

fn save_model_picker_usage_store(store: &ModelPickerUsageStore) {
    let Some(path) = model_picker_usage_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec_pretty(store) {
        let _ = std::fs::write(path, json);
    }
}

fn model_picker_usage_score(
    store: &ModelPickerUsageStore,
    model_name: &str,
    route: &PickerOption,
) -> u32 {
    store
        .selections
        .get(&model_picker_usage_key(model_name, route))
        .map(|entry| entry.count.saturating_mul(100).saturating_add(50))
        .unwrap_or(0)
}

fn record_model_picker_selection(model_name: &str, route: &PickerOption) {
    let mut store = load_model_picker_usage_store();
    store.version = MODEL_PICKER_USAGE_VERSION;
    let key = model_picker_usage_key(model_name, route);
    let entry = store.selections.entry(key).or_default();
    entry.count = entry.count.saturating_add(1);
    entry.last_selected_unix_secs = remote_model_catalog_observed_at_unix_secs();
    save_model_picker_usage_store(&store);
}

fn load_model_picker_favorites_store() -> ModelPickerFavoritesStore {
    let Some(path) = model_picker_favorites_path() else {
        return ModelPickerFavoritesStore::default();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return ModelPickerFavoritesStore::default();
    };
    let Ok(mut store) = serde_json::from_slice::<ModelPickerFavoritesStore>(&bytes) else {
        return ModelPickerFavoritesStore::default();
    };
    if store.version != MODEL_PICKER_FAVORITES_VERSION {
        return ModelPickerFavoritesStore::default();
    }
    // Favorites saved for "model (high)" rows mark the model's row.
    store.favorites = store
        .favorites
        .iter()
        .filter(|key| !key.trim().is_empty())
        .map(|key| model_picker_key_without_effort(key))
        .collect();
    store
}

fn save_model_picker_favorites_store(store: &ModelPickerFavoritesStore) {
    let Some(path) = model_picker_favorites_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec_pretty(store) {
        let _ = std::fs::write(path, json);
    }
}

fn model_picker_is_favorite(
    store: &ModelPickerFavoritesStore,
    model_name: &str,
    route: &PickerOption,
) -> bool {
    store
        .favorites
        .contains(&model_picker_usage_key(model_name, route))
}

/// Return the filtered position of the favorite after the current model in a
/// stable identity order. The runtime picker itself is sorted with the current
/// model first, so using its row order after reopening the picker can only
/// alternate between the current model and the highest-ranked other favorite.
fn next_model_favorite_after_current(picker: &InlineInteractiveState) -> Option<usize> {
    let mut favorites: Vec<(String, usize, bool)> = picker
        .filtered
        .iter()
        .enumerate()
        .filter_map(|(filtered_pos, &entry_idx)| {
            let entry = picker.entries.get(entry_idx)?;
            if !entry.is_favorite || !matches!(entry.action, PickerAction::Model) {
                return None;
            }
            let route = entry.active_option()?;
            Some((
                model_picker_usage_key(&model_entry_base_name(entry), route),
                filtered_pos,
                entry.is_current,
            ))
        })
        .collect();
    favorites.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    let next = favorites
        .iter()
        .position(|(_, _, is_current)| *is_current)
        .map(|current| (current + 1) % favorites.len())
        .unwrap_or(0);
    favorites
        .get(next)
        .map(|(_, filtered_pos, _)| *filtered_pos)
}

/// Keep the active route visible even when temporarily blocked. Without an
/// active row, prefer an available saved default, then an available route.
pub(super) fn model_picker_initial_selection(entries: &[PickerEntry]) -> usize {
    let available =
        |entry: &PickerEntry| entry.active_option().is_some_and(|route| route.available);
    entries
        .iter()
        .position(|entry| entry.is_current)
        .or_else(|| {
            entries
                .iter()
                .position(|entry| entry.is_default && available(entry))
        })
        .or_else(|| entries.iter().position(available))
        .unwrap_or(0)
}

fn picker_is_runtime_model_picker(picker: &InlineInteractiveState) -> bool {
    picker.is_loading_model_picker()
        || (picker.kind == PickerKind::Model
            && picker.effort_step.is_none()
            && picker
                .entries
                .iter()
                .any(|entry| matches!(entry.action, PickerAction::Model)))
}

pub(crate) use agent_routes::{AgentModelsPickerView, agent_models_picker_view};

fn key_char_eq_ignore_ascii_case(code: KeyCode, expected: char) -> bool {
    matches!(code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&expected))
}

fn remote_model_catalog_observed_at_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "queued_picker_submission_tests.rs"]
mod queued_picker_submission_tests;

#[cfg(test)]
#[path = "inline_interactive_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "inline_interactive/cloud_resume_tests.rs"]
mod cloud_resume_tests;
