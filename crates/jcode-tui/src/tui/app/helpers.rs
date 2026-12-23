// Purpose: Normalize queued prompts, expose app helpers and format provider effort, speed and account notices.
// Invariants: Respect browser suppression and SSH restrictions, mask account email and keep swarm effort transitions explicit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-tui/src/tui/app/copy_chain_tests.rs
// ├── crates/jcode-tui/src/tui/app/effort_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/account_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard_helper.rs
// ├── crates/jcode-tui/src/tui/app/helpers/effort_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/fast_mode.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_line_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_output.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_watch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/model_names.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/app/helpers_rate_limit_parse.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: crossterm [runtime]
// └── external: open [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/commands_remote.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_presentation.rs
// ├── crates/jcode-tui/src/tui/app/copy_chain_tests.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/effort_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/account_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/effort_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/productivity.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups/idle_send.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/support.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/connection_header.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/status_notice.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_snapshot_policy.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// └── crates/jcode-tui/src/tui/ui_input/overscroll_tests.rs
#![cfg_attr(test, allow(clippy::items_after_test_module))]

mod chatgpt_web_efforts;
mod clipboard_helper;
pub(super) use chatgpt_web_efforts::remote_metadata as remote_chatgpt_web_metadata;
pub(super) use chatgpt_web_efforts::{
    chatgpt_web_effort_label, chatgpt_web_reasoning_efforts, register_remote_chatgpt_web_reasoning,
};
mod git_line_cache;
#[cfg_attr(test, allow(dead_code))]
mod git_watch;
pub(crate) mod model_names;

#[path = "helpers_environment.rs"]
mod environment;
pub(crate) use environment::*;

use crossterm::event::{KeyCode, KeyModifiers};
use std::path::PathBuf;
mod clipboard;
mod git_cache;
mod git_output;
mod launch;
mod widget_cache;
pub(crate) use clipboard::*;
pub(crate) use git_cache::*;
pub(crate) use git_output::*;
pub(super) use launch::*;
pub(crate) use widget_cache::*;

/// Open a file/URL with the system opener, unless suppressed.
///
/// Every TUI-initiated `open::that_detached` must go through here: it honors
/// NO_BROWSER/JCODE_NO_BROWSER and refuses to open anything from test binaries
/// (`browser_suppressed` detects the test harness), so `cargo test` runs never
/// pop browser windows, image viewers, or OAuth pages on the developer's
/// desktop.
pub(crate) fn open_path_or_url_detached(
    target: impl AsRef<std::ffi::OsStr>,
) -> std::io::Result<()> {
    if crate::tui::is_ssh_remote() {
        let target = target.as_ref().to_string_lossy();
        if !target.starts_with("https://") && !target.starts_with("http://") {
            return Err(std::io::Error::other(
                "remote file opening is unavailable over SSH; open it on the remote host or ask the agent to read it",
            ));
        }
    }
    if crate::auth::browser_suppressed(false) {
        return Err(std::io::Error::other(
            "opening files/URLs is suppressed (NO_BROWSER/JCODE_NO_BROWSER or test harness)",
        ));
    }
    open::that_detached(target)
}

#[derive(Clone)]
pub(super) struct CachedContextSnapshot {
    pub session_key: String,
    pub is_remote: bool,
    pub display_messages_version: u64,
    pub context_revision: u64,
    pub message_count: usize,
    pub compaction_count: usize,
    pub compaction_summary_chars: usize,
    pub is_compacting: bool,
    pub snapshot: crate::tui::ContextSnapshot,
}

pub(super) fn extract_bracketed_system_message(message: &str) -> Option<String> {
    let trimmed = message.trim();
    let body = trimmed.strip_prefix("[SYSTEM:")?.trim_start();
    let body = body.strip_suffix(']').unwrap_or(body).trim();
    if body.is_empty() {
        None
    } else {
        Some(body.to_string())
    }
}

pub(super) fn partition_queued_messages(
    messages: Vec<String>,
    reminders: Vec<String>,
) -> (Vec<String>, Option<String>, Vec<String>) {
    let mut user_messages = Vec::new();
    let mut display_system_messages = Vec::new();
    let mut reminder_parts = reminders;

    for message in messages {
        if let Some(system_message) = extract_bracketed_system_message(&message) {
            reminder_parts.push(system_message.clone());
            display_system_messages.push(system_message);
        } else {
            user_messages.push(message);
        }
    }

    let reminder = if reminder_parts.is_empty() {
        None
    } else {
        Some(reminder_parts.join("\n\n"))
    };

    (user_messages, reminder, display_system_messages)
}

#[cfg(target_os = "macos")]
pub(super) fn ctrl_bracket_fallback_to_esc(code: &mut KeyCode, modifiers: &mut KeyModifiers) {
    if !modifiers.contains(KeyModifiers::CONTROL) {
        return;
    }
    if *code == KeyCode::Esc {
        *code = KeyCode::Char('[');
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn ctrl_bracket_fallback_to_esc(_code: &mut KeyCode, _modifiers: &mut KeyModifiers) {}

/// Debug command file path
pub(super) fn debug_cmd_path() -> PathBuf {
    if let Ok(path) = jcode_env::var("JCODE_DEBUG_CMD_PATH") {
        return PathBuf::from(path);
    }
    std::env::temp_dir().join("jcode_debug_cmd")
}

/// Debug response file path
pub(super) fn debug_response_path() -> PathBuf {
    if let Ok(path) = jcode_env::var("JCODE_DEBUG_RESPONSE_PATH") {
        return PathBuf::from(path);
    }
    std::env::temp_dir().join("jcode_debug_response")
}

#[path = "helpers_rate_limit_parse.rs"]
mod rate_limit_parse;
pub(super) use rate_limit_parse::*;

pub(super) fn is_context_limit_error(error: &str) -> bool {
    crate::network_retry::hosted_turn_stop(error).is_none()
        && (crate::provider::openai_request::is_openai_encrypted_content_too_large_error(error)
            || crate::compaction::is_context_limit_error(error))
}

/// Whether `error` is a provider HTTP 413 "request too large" / payload-size
/// rejection. This is distinct from a token-context overflow: it is driven by
/// the serialized request body size (dominated by inline base64 images), so it
/// is recovered by stripping oversized images rather than by token compaction.
pub(super) fn is_request_payload_too_large_error(error: &str) -> bool {
    crate::network_retry::hosted_turn_stop(error).is_none()
        && crate::compaction::is_request_payload_too_large_error(error)
}

pub(super) fn format_cache_footer(
    read_tokens: Option<u64>,
    write_tokens: Option<u64>,
) -> Option<String> {
    let _ = (read_tokens, write_tokens);
    None
}

/// Format token count for display (e.g., 63000 -> "63K")
pub(super) fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.0}k", tokens as f64 / 1_000.0)
    } else {
        format!("{}", tokens)
    }
}

#[cfg(test)]
#[path = "copy_chain_tests.rs"]
mod copy_chain_tests;

pub(crate) fn effort_display_label(effort: &str) -> &str {
    effort_display_label_with_root(effort, crate::prompt::swarm_root_reasoning_effort(effort))
}

// Keep finite, validated effort labels static so autocomplete can share them
// without allocations or leaking dynamically formatted strings.
fn effort_display_label_with_root<'a>(effort: &'a str, root: Option<&str>) -> &'a str {
    macro_rules! swarm_label {
        ($mode:literal, $detail:literal) => {
            match root.unwrap_or("low") {
                "none" => concat!($mode, " (None + ", $detail, ") [Beta]"),
                "minimal" => concat!($mode, " (Minimal + ", $detail, ") [Beta]"),
                "low" => concat!($mode, " (Low + ", $detail, ") [Beta]"),
                "medium" => concat!($mode, " (Medium + ", $detail, ") [Beta]"),
                "high" => concat!($mode, " (High + ", $detail, ") [Beta]"),
                "xhigh" => concat!($mode, " (xHigh + ", $detail, ") [Beta]"),
                _ => concat!($mode, " (Max + ", $detail, ") [Beta]"),
            }
        };
    }
    match effort {
        "swarm" => swarm_label!("Swarm", "parallel agents"),
        "max" => "Max",
        "persistent" => "Persistent (up to 24h)",
        "xhigh" => "xHigh",
        "high" => "High",
        "medium" => "Medium",
        "low" => "Low",
        "none" => "None",
        other => other,
    }
}

pub(super) fn inferred_reasoning_efforts(
    provider_name: Option<&str>,
    model_name: Option<&str>,
) -> Vec<&'static str> {
    // ChatGPT web routes use their own account-catalog ladder and labels.
    // Prefer server route metadata on remote clients, which need not have
    // a local ChatGPT login or a copy of the server's catalog.
    if let Some(model) = model_name
        && jcode_provider_core::is_chatgpt_web_model(model)
    {
        return chatgpt_web_reasoning_efforts(model);
    }
    // The remote client only knows the provider/model names, not the runtime's
    // available_efforts(). On a local connection its named profiles are the
    // same config the server uses, including explicit capability overrides.
    if !crate::tui::is_ssh_remote()
        && let Some(efforts) =
            named_profile_reasoning_efforts(crate::config::config(), provider_name, model_name)
    {
        return efforts;
    }
    jcode_provider_core::inferred_reasoning_efforts(provider_name, model_name)
}

pub(super) use crate::provider::named_profile_reasoning_efforts;

/// Step ordinary reasoning levels, entering orchestration only above an
/// explicitly selected maximum. Missing levels never activate orchestration.
pub(super) fn cycled_effort_index(
    efforts: &[&str],
    current: Option<&str>,
    direction: i8,
) -> Option<usize> {
    let ordinary = |index: &usize| !crate::prompt::is_swarm_effort(efforts[*index]);
    let first = (0..efforts.len()).find(ordinary)?;
    let highest = (0..efforts.len()).rfind(ordinary)?;
    let Some(index) = current.and_then(|value| efforts.iter().position(|effort| *effort == value))
    else {
        return Some(if direction > 0 {
            highest
        } else {
            (0..highest).rfind(ordinary).unwrap_or(highest)
        });
    };
    Some(if direction > 0 {
        if crate::prompt::is_swarm_effort(efforts[index]) {
            first
        } else {
            (index + 1..efforts.len())
                .find(ordinary)
                .or_else(|| {
                    efforts
                        .iter()
                        .position(|effort| crate::prompt::is_swarm_effort(effort))
                })
                .unwrap_or(first)
        }
    } else {
        (0..index).rfind(ordinary).unwrap_or(highest)
    })
}

#[cfg(test)]
#[path = "effort_followup_tests.rs"]
mod effort_followup_tests;

/// Display fallback only. Unset-effort stepping keeps its directional semantics.
pub(super) fn default_effort_bar_index(efforts: &[&str]) -> Option<usize> {
    efforts
        .iter()
        .rposition(|effort| !matches!(*effort, "swarm" | "swarm-deep"))
}

mod fast_mode;
pub(super) use fast_mode::*;

/// Suffix for "Switched to model" notices: auth method plus the masked
/// account email (e.g. `j***y@gmail.com`) when the route uses OAuth, so the
/// account is recognizable without exposing the full address on screen.
pub(crate) fn switched_model_account_suffix(
    auth_label: Option<&str>,
    oauth_email: Option<&str>,
) -> String {
    let email = oauth_email
        .map(str::trim)
        .filter(|email| !email.is_empty())
        .map(mask_email);
    match (auth_label, email) {
        (Some(label), Some(email)) => format!(" (via {label} · {email})"),
        (Some(label), None) => format!(" (via {label})"),
        (None, Some(email)) => format!(" ({email})"),
        (None, None) => String::new(),
    }
}

/// Notice after switching the active saved account. The switch rebinds this
/// session and becomes the default for new sessions, but other sessions that
/// are already running keep the credentials they loaded.
#[cfg(test)]
pub(super) fn account_switch_notice(provider: &str, label: &str) -> String {
    format!(
        "Switched {provider} account to `{label}` for this session and new sessions. \
         Other running sessions keep their current account until they reload."
    )
}

pub(super) use crate::auth::account_store::mask_email;

#[cfg(test)]
#[path = "helpers_tests.rs"]
mod helpers_tests;

#[cfg(test)]
#[path = "helpers/account_notice_tests.rs"]
mod account_notice_tests;

#[cfg(test)]
mod effort_tests;
