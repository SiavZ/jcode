// Purpose: Track the latest quota windows reported by each provider CLI instance and login scope.
// Invariants: Only live owner generations can publish. Changing login scope invalidates prior owners and clearing the last owner removes its report.
// Outbound module/file tree:
// crates/jcode-provider-core/src/cli_usage.rs
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-protocol/src/wire/events/stream_events.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage_tests.rs
// └── crates/jcode-tui/src/tui/app/usage_reset/state.rs
//! Keep the quota windows a provider CLI reported about its own login, in the account-usage shape.
//! Only reported values are stored; one entry per CLI instance, replaced on each report.
//!
//! Quota windows a provider CLI reported about its own login.
//!
//! The Claude Code CLI signs in on its own, so its account is not a saved
//! jcode account and the daemon's OAuth usage poll never sees it. Its runtime
//! records each `rate_limit_event` here, and the daemon adds these entries to
//! its account-usage report. Only reported values are kept: no entry exists
//! until a CLI reported one.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// One quota window, in the `_jcode/account_usage` window shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliUsageWindow {
    pub id: String,
    /// `session`, `weekly` or `other`.
    pub kind: String,
    pub label: String,
    /// 0..=100.
    pub used_percent: f64,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_duration_mins: Option<u32>,
}

/// One CLI login's last reported usage, in the `_jcode/account_usage`
/// account shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliAccountUsage {
    /// Stable CLI instance id. Older daemons omit it and cannot attribute a report.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance_id: String,
    /// `anthropic` for Claude Code.
    pub provider: String,
    pub label: String,
    /// The CLI rejected a turn at a hard limit when this was reported.
    pub exhausted: bool,
    /// RFC 3339 time the CLI reported these values.
    pub checked_at: String,
    pub windows: Vec<CliUsageWindow>,
}

/// Last report per CLI login, keyed by the runtime's instance id.
#[derive(Default)]
pub struct CliUsageStore(Mutex<Vec<Entry>>);

struct Entry {
    key: String,
    scope: String,
    generation: u64,
    owners: Vec<u64>,
    usage: Option<CliAccountUsage>,
}

impl CliUsageStore {
    pub const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Share a login across live children; a changed login rejects every older owner.
    pub fn begin(&self, key: &str, scope: &str) -> u64 {
        let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = entries.iter_mut().find(|entry| entry.key == key) {
            entry.generation += 1;
            if entry.scope != scope {
                entry.scope = scope.into();
                entry.owners.clear();
                entry.usage = None;
            }
            entry.owners.push(entry.generation);
            return entry.generation;
        }
        entries.push(Entry {
            key: key.into(),
            scope: scope.into(),
            generation: 1,
            owners: vec![1],
            usage: None,
        });
        1
    }

    pub fn clear(&self, key: &str, generation: u64) {
        let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.key == key && entry.owners.contains(&generation))
        {
            entry.owners.retain(|owner| *owner != generation);
            if entry.owners.is_empty() {
                entry.usage = None;
            }
        }
    }

    /// Replace only the current child/login's report.
    pub fn record(&self, key: &str, generation: u64, mut usage: CliAccountUsage) {
        usage.instance_id = key.to_string();
        let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.key == key && entry.owners.contains(&generation))
        {
            entry.usage = Some(usage);
        }
    }

    pub fn list(&self) -> Vec<CliAccountUsage> {
        let entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        entries
            .iter()
            .filter_map(|entry| entry.usage.clone())
            .collect()
    }
}

static STORE: CliUsageStore = CliUsageStore::new();

/// Record a CLI's latest report for this process.
pub fn record_cli_account_usage(key: &str, generation: u64, usage: CliAccountUsage) {
    STORE.record(key, generation, usage);
}

pub fn begin_cli_account_usage(key: &str, scope: &str) -> u64 {
    STORE.begin(key, scope)
}

pub fn clear_cli_account_usage(key: &str, generation: u64) {
    STORE.clear(key, generation);
}

/// Every CLI login that reported usage in this process.
pub fn cli_account_usage() -> Vec<CliAccountUsage> {
    STORE.list()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(label: &str, percent: f64) -> CliAccountUsage {
        CliAccountUsage {
            instance_id: String::new(),
            provider: "anthropic".into(),
            label: label.into(),
            exhausted: false,
            checked_at: "2026-12-01T10:00:00Z".into(),
            windows: vec![CliUsageWindow {
                id: "five_hour".into(),
                kind: "session".into(),
                label: "5h".into(),
                used_percent: percent,
                resets_at: None,
                window_duration_mins: Some(300),
            }],
        }
    }

    #[test]
    fn store_is_empty_until_reported_and_keeps_the_latest_per_key() {
        let store = CliUsageStore::new();
        assert!(store.list().is_empty());
        let default = store.begin("default", "default-login");
        let work = store.begin("work", "work-login");
        store.record("default", default, usage("Claude Code", 10.0));
        store.record("work", work, usage("Claude Code (work)", 20.0));
        store.record("default", default, usage("Claude Code", 30.0));
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].instance_id, "default");
        assert_eq!(list[1].instance_id, "work");
        assert_eq!(list[0].windows[0].used_percent, 30.0);
        assert_eq!(list[1].label, "Claude Code (work)");
    }

    #[test]
    fn serializes_in_the_extension_account_shape() {
        let value = serde_json::to_value(usage("Claude Code", 35.0)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "provider": "anthropic", "label": "Claude Code", "exhausted": false,
                "checkedAt": "2026-12-01T10:00:00Z",
                "windows": [{"id": "five_hour", "kind": "session", "label": "5h",
                    "usedPercent": 35.0, "windowDurationMins": 300}]
            })
        );
        let legacy = serde_json::from_value::<CliAccountUsage>(value).unwrap();
        assert!(legacy.instance_id.is_empty());
    }

    #[test]
    fn replacing_one_login_clears_its_usage_and_rejects_late_reports_without_touching_others() {
        let store = CliUsageStore::new();
        let old = store.begin("default", "old-login");
        let work = store.begin("work", "work-login");
        store.record("default", old, usage("Old login", 10.0));
        store.record("work", work, usage("Work", 25.0));
        let current = store.begin("default", "new-login");
        assert_eq!(
            store.list(),
            vec![CliAccountUsage {
                instance_id: "work".into(),
                ..usage("Work", 25.0)
            }]
        );
        store.record("default", old, usage("Late old login", 90.0));
        assert_eq!(store.list().len(), 1);
        store.record("default", current, usage("New login", 40.0));
        store.clear("default", old);
        assert_eq!(
            store.list().len(),
            2,
            "retiring the old child cannot erase its replacement"
        );
        store.clear("default", current);
        store.record("default", current, usage("Retired child", 50.0));
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].instance_id, "work");
    }

    #[test]
    fn concurrent_children_of_one_login_keep_each_others_usage_until_the_login_changes() {
        let store = CliUsageStore::new();
        let first = store.begin("default", "same-login");
        store.record("default", first, usage("Shared", 10.0));
        let second = store.begin("default", "same-login");
        assert_eq!(store.list()[0].windows[0].used_percent, 10.0);
        store.record("default", first, usage("Shared", 20.0));
        store.record("default", second, usage("Shared", 30.0));
        store.clear("default", second);
        assert_eq!(store.list()[0].windows[0].used_percent, 30.0);
        store.record("default", first, usage("Shared", 40.0));
        store.record("default", second, usage("Retired", 90.0));
        assert_eq!(store.list()[0].windows[0].used_percent, 40.0);
        let current = store.begin("default", "changed-login");
        assert!(store.list().is_empty());
        store.record("default", first, usage("Old account", 90.0));
        assert!(store.list().is_empty());
        store.record("default", current, usage("New account", 5.0));
        store.clear("default", first);
        assert_eq!(store.list()[0].windows[0].used_percent, 5.0);
    }
}
