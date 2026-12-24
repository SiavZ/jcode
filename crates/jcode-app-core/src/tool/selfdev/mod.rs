// Purpose: Define build and reload state, action schemas, session checks and source checkout resolution.
// Invariants: Limit actions by session mode, prefer the working checkout and use a positive reload timeout.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/launch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/logs.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/tool/selfdev/setup.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/ui_diff.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/server/client_actions_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/daemon_stop.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns_tests.rs
// ├── crates/jcode-app-core/src/server/reload_shutdown_intent_tests.rs
// ├── crates/jcode-app-core/src/server/reload_snapshots.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/launch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reconcile_bootstrap_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_timeout_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/tool/selfdev/setup.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/reconciliation.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/session_actions.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/goals.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_context_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

//! Self-development tool - manage canary builds when working on jcode itself

use crate::background::{self, TaskResult};
use crate::build;
use crate::bus::BackgroundTaskStatus;
use crate::protocol::{ServerEvent, TranscriptMode};
use crate::server;
use crate::session;
use crate::session_launch;
use crate::storage;
use crate::tool::{Tool, ToolContext, ToolExecutionMode, ToolOutput};
use anyhow::Result;
use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

mod build_execution;
mod build_lock;
mod build_queue;
mod build_reload;
mod build_requests;
mod dispatch;
mod launch;
mod logs;
mod reload;
mod reload_target;
mod session_support;
mod setup;
mod status;
#[cfg(test)]
mod tests;
mod ui_diff;

pub use launch::{SelfDevLaunchResult, enter_selfdev_session, schedule_selfdev_prompt_delivery};
pub use reload::{
    EXECUTION_RETRY_PREFIX, INTERRUPTED_TURN_TAG, ReloadRecoveryDirective, interrupted_turn_id,
    persisted_background_tasks_note, same_interrupted_turn,
};
pub use status::selfdev_status_output;

/// Public GitHub source used when cloning the jcode repository for self-dev.
pub const JCODE_REPO_URL: &str = "https://github.com/1jehuang/jcode.git";

#[derive(Debug, Deserialize)]
struct SelfDevInput {
    action: String,
    /// Optional prompt to seed the spawned self-dev session.
    #[serde(default)]
    prompt: Option<String>,
    /// Optional context for reload - what the agent is working on
    #[serde(default)]
    context: Option<String>,
    /// Why this build is needed; shown to other queued/blocked agents.
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    release_notes: Option<String>,
    /// Build target for selfdev build: auto, tui, or all.
    #[serde(default)]
    target: Option<String>,
    /// Whether to notify the requesting agent when the queued background build completes.
    #[serde(default)]
    notify: Option<bool>,
    /// Whether to wake the requesting agent when the queued background build completes.
    #[serde(default)]
    wake: Option<bool>,
    /// Build request id for actions like cancel-build.
    #[serde(default)]
    request_id: Option<String>,
    /// Background task id for actions like cancel-build.
    #[serde(default)]
    task_id: Option<String>,
    /// Terminal cell size for action=screenshot/before-after (default "110x34").
    #[serde(default)]
    size: Option<String>,
    /// Short name/slug for action=screenshot output file.
    #[serde(default)]
    label: Option<String>,
    /// Optional 0-based start:end row crop for action=screenshot.
    #[serde(default)]
    crop_rows: Option<String>,
    /// Path to before cells JSON or PNG for action=before-after.
    #[serde(default)]
    before: Option<String>,
    /// Optional path to after cells JSON or PNG for action=before-after (defaults to live capture).
    #[serde(default)]
    after: Option<String>,
    /// Optional 0-based start:end row crop for before cells in action=before-after.
    #[serde(default)]
    before_crop_rows: Option<String>,
    /// Optional 0-based start:end row crop for after cells in action=before-after.
    #[serde(default)]
    after_crop_rows: Option<String>,
    /// Badge label for before panel in action=before-after.
    #[serde(default)]
    before_label: Option<String>,
    /// Badge label for after panel in action=before-after.
    #[serde(default)]
    after_label: Option<String>,
    /// Title above both panels in action=before-after.
    #[serde(default)]
    title: Option<String>,
    /// Output PNG path for action=screenshot or action=before-after.
    #[serde(default)]
    output: Option<String>,
    /// Draw automatic red/green diff highlight boxes (default true; set false for layout/size changes).
    #[serde(default)]
    highlight_diff: Option<bool>,
    /// Auto-crop around changed pixels in action=before-after.
    #[serde(default)]
    auto_crop: Option<bool>,
    /// Redact emails, home paths, and API tokens in cell captures (default true).
    #[serde(default)]
    sanitize: Option<bool>,
    /// Replace live session transcript with a synthetic demo transcript during capture (default true).
    #[serde(default)]
    synthetic: Option<bool>,
    /// Save before-after PNG to `changelog/discord/selfdev-<slug>.png` so the next Discord prerelease auto-attaches it.
    #[serde(default)]
    attach_to_discord: Option<bool>,
}

/// Context saved before reload, restored after restart
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReloadContext {
    /// What the agent was working on (user-provided or auto-detected)
    pub task_context: Option<String>,
    /// Version before reload
    pub version_before: String,
    /// New version (target)
    pub version_after: String,
    /// Session ID
    pub session_id: String,
    /// Timestamp
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BuildRequestState {
    Queued,
    Building,
    Attached,
    Completed,
    Superseded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BuildRequest {
    request_id: String,
    background_task_id: Option<String>,
    session_id: String,
    session_short_name: Option<String>,
    session_title: Option<String>,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_notes: Option<String>,
    repo_dir: String,
    #[serde(default)]
    repo_scope: String,
    #[serde(default)]
    worktree_scope: String,
    command: String,
    requested_at: String,
    started_at: Option<String>,
    completed_at: Option<String>,
    state: BuildRequestState,
    version: Option<String>,
    #[serde(default)]
    dedupe_key: Option<String>,
    #[serde(default)]
    requested_source: Option<build::SourceState>,
    #[serde(default)]
    built_source: Option<build::SourceState>,
    #[serde(default)]
    published_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_current_version: Option<String>,
    #[serde(default)]
    last_progress: Option<String>,
    #[serde(default)]
    validated: bool,
    error: Option<String>,
    output_file: Option<String>,
    status_file: Option<String>,
    attached_to_request_id: Option<String>,
}

struct BuildLockGuard {
    file: Option<std::fs::File>,
    path: PathBuf,
}

type SelfDevBuildCommand = build::SelfDevBuildCommand;

impl Drop for BuildLockGuard {
    fn drop(&mut self) {
        // Windows does not allow deleting an open lock file. Close the handle
        // before unlinking so self-dev builds do not leave a permanent lock.
        self.file.take();
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn(&format!("Could not remove self-dev build lock: {error}"));
        }
    }
}

#[derive(Default)]
pub struct SelfDevTool;

impl SelfDevTool {
    pub fn new() -> Self {
        Self
    }

    /// Description shown to the model, tailored to whether this is a self-dev
    /// session. Outside self-dev mode the tool is an on-ramp (enter/setup/
    /// reload/find-config); inside self-dev it manages builds and reloads.
    pub fn description_for(is_selfdev: bool) -> &'static str {
        if is_selfdev {
            "Manage self-dev builds, live reloads, and UI diffs while working on jcode itself."
        } else {
            "Enter self-dev mode to work on jcode itself: setup, reload, find config/paths."
        }
    }

    /// JSON schema advertised to the model, tailored to the session mode.
    ///
    /// Outside self-dev mode only the on-ramp actions are exposed
    /// (`enter`, `setup`, `reload`, `find-config`, `status`). Inside a self-dev
    /// session only active build/reload/UI-diff actions are exposed, with
    /// maintainer-only release fields gated behind `[selfdev] maintainer = true`.
    pub fn schema_for(is_selfdev: bool) -> Value {
        Self::schema_for_mode(is_selfdev, crate::config::config().selfdev.maintainer)
    }

    pub fn schema_for_mode(is_selfdev: bool, is_maintainer: bool) -> Value {
        if is_selfdev {
            let mut actions = vec![
                "build-reload",
                "build",
                "reload",
                "cancel-build",
                "reload-bridge",
                "status",
                "screenshot",
                "before-after",
            ];
            if is_maintainer {
                actions.push("logs");
            }
            let mut props = serde_json::Map::new();
            props.insert("intent".into(), super::intent_schema_property());
            props.insert(
                "action".into(),
                json!({
                    "type": "string",
                    "enum": actions,
                    "description": "Action. `build-reload` builds and live-reloads onto the new binary in one call. `reload-bridge` restarts the harness API bridge (Desktop/SDK socket) as a daemon task; never restart it by hand from bash. `screenshot` captures the live TUI (default 64x34 synthetic) as cells JSON + HiDPI PNG; `before-after` composes a side-by-side diff PNG."
                }),
            );
            props.insert("context".into(), json!({ "type": "string", "description": "Optional context restored after reload." }));
            props.insert("reason".into(), json!({ "type": "string", "description": "Optional short note shown to concurrent queued agents." }));
            if is_maintainer {
                props.insert(
                    "release_notes".into(),
                    json!({
                        "type": "string",
                        "description": "Optional public highlights for async prerelease publishing on pushed master commits. If omitted, highlights are auto-generated from commit subjects."
                    }),
                );
            }
            props.insert(
                "target".into(),
                json!({
                    "type": "string",
                    "enum": ["auto", "tui", "all"],
                    "description": "Build target for build/build-reload (default auto)."
                }),
            );
            props.insert("request_id".into(), json!({ "type": "string" }));
            props.insert("task_id".into(), json!({ "type": "string" }));
            props.insert("size".into(), json!({ "type": "string", "description": "Terminal WxH cells for screenshot/before-after (default 110x34)." }));
            props.insert(
                "label".into(),
                json!({ "type": "string", "description": "Slug for screenshot output filename." }),
            );
            props.insert("crop_rows".into(), json!({ "type": "string", "description": "0-based start:end row crop for screenshot." }));
            props.insert("before".into(), json!({ "type": "string", "description": "Before cells JSON or PNG path for action=before-after." }));
            props.insert("after".into(), json!({ "type": "string", "description": "After cells JSON or PNG path for action=before-after; omit to capture live TUI now." }));
            props.insert("before_crop_rows".into(), json!({ "type": "string", "description": "0-based start:end row crop for before panel." }));
            props.insert("after_crop_rows".into(), json!({ "type": "string", "description": "0-based start:end row crop for after panel." }));
            props.insert(
                "before_label".into(),
                json!({ "type": "string", "description": "Before badge text." }),
            );
            props.insert(
                "after_label".into(),
                json!({ "type": "string", "description": "After badge text." }),
            );
            props.insert(
                "title".into(),
                json!({ "type": "string", "description": "Header title for action=before-after." }),
            );
            props.insert("output".into(), json!({ "type": "string", "description": "Output PNG path for screenshot/before-after." }));
            props.insert("highlight_diff".into(), json!({ "type": "boolean", "description": "Draw red/green diff highlight boxes (default true; false for whole-widget size/layout changes)." }));
            props.insert("auto_crop".into(), json!({ "type": "boolean", "description": "Auto-crop both panels around the diff bounding box." }));
            props.insert("sanitize".into(), json!({ "type": "boolean", "description": "Redact emails, home paths, and API tokens in cell captures (default true)." }));
            props.insert("synthetic".into(), json!({ "type": "boolean", "description": "Synthesize a clean demo transcript instead of capturing real session history (default true)." }));
            if is_maintainer {
                props.insert(
                    "attach_to_discord".into(),
                    json!({
                        "type": "boolean",
                        "description": "Save PNG to changelog/discord/selfdev-<slug>.png so the next self-dev Discord update auto-attaches it after commit & push."
                    }),
                );
            }
            json!({
                "type": "object",
                "properties": props,
                "required": ["action"]
            })
        } else {
            json!({
                "type": "object",
                "properties": {
                    "intent": super::intent_schema_property(),
                    "action": {
                        "type": "string",
                        "enum": [
                            "enter",
                            "setup",
                            "reload",
                            "status",
                            "find-config"
                        ],
                        "description": "Action. `enter` starts a self-dev session; `setup` installs prerequisites; `reload` restarts jcode."
                    },
                    "prompt": {
                        "type": "string",
                        "description": "Optional task to seed the spawned self-dev session when action=enter."
                    }
                },
                "required": ["action"]
            })
        }
    }
}
