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
mod setup;
mod status;
#[cfg(test)]
mod tests;
mod ui_diff;

pub use launch::{enter_selfdev_session, schedule_selfdev_prompt_delivery};
pub use reload::{ReloadRecoveryDirective, persisted_background_tasks_note};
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

#[derive(Debug, Clone)]
pub struct SelfDevLaunchResult {
    pub session_id: String,
    pub repo_dir: PathBuf,
    pub launched: bool,
    pub test_mode: bool,
    pub exe: Option<PathBuf>,
    pub inherited_context: bool,
}

impl SelfDevLaunchResult {
    pub fn command_preview(&self) -> Option<String> {
        self.exe
            .as_ref()
            .map(|exe| format!("{} --resume {} self-dev", exe.display(), self.session_id))
    }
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

impl SelfDevTool {
    fn is_test_session() -> bool {
        jcode_env::var("JCODE_TEST_SESSION")
            .map(|value| {
                let trimmed = value.trim();
                !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
            })
            .unwrap_or(false)
    }

    fn reload_timeout_secs() -> u64 {
        jcode_env::var("JCODE_SELFDEV_RELOAD_TIMEOUT_SECS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|secs| *secs > 0)
            .unwrap_or(15)
    }

    /// How long `build-reload` waits inline for the queued build (and any
    /// builds ahead of it in the queue) to finish before giving up and telling
    /// the agent to reload manually.
    fn build_reload_wait_secs() -> u64 {
        jcode_env::var("JCODE_SELFDEV_BUILD_WAIT_SECS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|secs| *secs > 0)
            .unwrap_or(1800)
    }

    fn session_is_selfdev(session_id: &str) -> bool {
        session::Session::load(session_id)
            .map(|session| session.is_canary)
            .unwrap_or(false)
    }

    /// Guidance returned when a self-dev-only action is requested from a regular
    /// session. Points the agent at `selfdev enter` to get the full toolset.
    fn selfdev_only_action_message(action: &str) -> String {
        format!(
            "`selfdev {action}` is only available inside a self-dev session. \
             Run `selfdev enter` first (optionally with a `prompt`) to open a \
             self-dev session, which exposes builds, tests, reloads, and the \
             debug socket."
        )
    }

    fn resolve_repo_dir(working_dir: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        if let Some(dir) = working_dir {
            for ancestor in dir.ancestors() {
                if build::is_jcode_repo(ancestor) {
                    return Some(ancestor.to_path_buf());
                }
            }
        }

        build::get_repo_dir()
    }

    fn launch_binary() -> Result<std::path::PathBuf> {
        build::client_update_candidate(true)
            .map(|(path, _label)| path)
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| anyhow::anyhow!("Could not resolve jcode executable to launch"))
    }
}
