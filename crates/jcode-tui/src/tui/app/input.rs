// Purpose: Expose composer actions, prepared drafts and printable key translation to the app.
// Invariants: Preserve routing text separately from transport text and respect layout-translated characters.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-app-core/src/mission.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/image_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input/inline_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/newline.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_transcript.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-tui/src/tui/app/input/shell_commands.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/ssh_loop_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_reports.rs
// ├── crates/jcode-tui/src/tui/app/input/video_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/word_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/inline_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/shell_commands.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/prepared_command.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/checkpoint_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01_runtime_mode_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/release_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/improvement_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
// ├── crates/jcode-tui/src/tui/app/tests/daemon_poke.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/hotkey_feedback_e2e.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/interleave_images_guard.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1642_panel_dismiss.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_496_input_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_544_paste_enter.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_699_ctrl_d_delete.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/keybinding_hot_reload.rs
// ├── crates/jcode-tui/src/tui/app/tests/latex_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_transcript_scroll_perf.rs
// ├── crates/jcode-tui/src/tui/app/tests/merge_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/overnight_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/token_usage_streaming.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/pending_model_switch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/paste_ownership_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_viewport.rs
// ├── crates/jcode-tui/src/tui/app/tests/resume_search_first.rs
// ├── crates/jcode-tui/src/tui/app/tests/resume_selection_intent.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_invocation_multi_word.rs
// ├── crates/jcode-tui/src/tui/app/tests/slash_command_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/smoothness_benchmark.rs
// ├── crates/jcode-tui/src/tui/app/tests/spinner_slash_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/side_panel_input_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/streaming_hash.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/tests/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_completion.rs
// └── crates/jcode-tui/src/tui/app/tests/usage_limit_resume.rs
#![cfg_attr(test, allow(clippy::items_after_test_module))]

#[path = "input_dropped_files.rs"]
mod dropped_files;
use crate::tui::attachment;
use dropped_files::DroppedFiles;
pub(super) use dropped_files::parse_dropped_paths;

#[path = "input_submission_limits.rs"]
mod submission_limits;
use submission_limits::{input_exceeds_submit_limit, merge_turn_reminders};

mod terminal_reports;
mod word_boundaries;

#[path = "input/shell_commands.rs"]
mod shell_commands;
pub(super) mod terminal_replies;
use super::input_images::attach_image;
pub(super) use super::input_images::take_prepared_input;
use shell_commands::*;
pub(super) use terminal_replies::strip_osc_color_replies;
#[path = "input_key_dispatch.rs"]
mod key_dispatch;

use super::{
    App, DisplayMessage, Message, ProcessingStatus, Role, SendAction, commands,
    ctrl_bracket_fallback_to_esc, is_context_limit_error, is_request_payload_too_large_error,
    remote,
};
use crate::bus::{
    Bus, BusEvent, ClipboardPasteCompleted, ClipboardPasteContent, ClipboardPasteKind,
    InputShellCompleted,
};
use crate::tui::terminal_events::EventStream;
use crate::util::truncate_str;
use anyhow::Result;
use base64::Engine;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::DefaultTerminal;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

#[cfg(test)]
mod drop_tests;
/// Streaming reasoning region, split out to keep this file under the
/// code-size budget. See the module docs for the byte-offset invariant.
mod reasoning_region;
#[cfg(test)]
mod video_tests;

const INPUT_SHELL_MAX_OUTPUT_LEN: usize = 30_000;

pub(super) use word_boundaries::floor_char_boundary;

mod reasoning_transcript;
pub(super) use reasoning_transcript::strip_reasoning_lines;

fn mission_turn_reminder(session_id: &str) -> Option<String> {
    crate::mission::active_system_reminder(session_id)
        .map_err(|err| crate::logging::warn(&format!("failed to load active mission: {err}")))
        .ok()
        .flatten()
}

pub(super) use super::input_images::PreparedInput;
pub(super) use super::runtime_types::extract_input_shell_command;

// Roughly 500k English words at ~6 bytes/word including spaces. This is still
// low enough to avoid multi-megabyte submit-path hangs while allowing very large logs.
pub(super) const MAX_SUBMITTED_TEXT_BYTES: usize = 3 * 1024 * 1024;

mod clipboard;
pub(super) use clipboard::*;
mod drops;
pub(super) use drops::*;
mod hooks;
pub(super) use hooks::ComposerHooks;
mod editing;
pub(super) use editing::*;
mod history;
pub(super) use history::*;
mod queue;
pub(super) use queue::*;
mod auto_poke;
mod followups;
mod session_routing;
pub(super) use session_routing::*;
mod control_keys;
pub(super) use control_keys::*;
mod shortcuts;
pub(super) use shortcuts::*;
mod modal;
pub(super) use modal::*;
mod basic_keys;
pub(super) use basic_keys::*;
mod events;
mod paste_completion;
mod redraw;
mod session_save;
mod streaming;
mod submission;

#[cfg(test)]
mod inline_tests;

pub(in crate::tui::app) mod newline;
mod paste_dispatch;
pub(super) use super::input_images::{expand_paste_spans, paste_placeholder_spans};
mod paste_guard;
pub(super) use paste_dispatch::{handle_paste, handle_text_paste};
#[cfg(test)]
pub(in crate::tui::app) use paste_guard::expire_for_test as paste_guard_expire_for_test;
#[cfg(test)]
pub(crate) use paste_guard::tiny_png_bytes_for_test;

pub(super) use terminal_reports::strip_terminal_control_sequences;

fn associated_text_for_key_event(_event: &KeyEvent) -> Option<String> {
    // Future hook: prefer terminal-provided associated text when crossterm exposes it.
    // Today crossterm does not surface this on KeyEvent even though the kitty protocol
    // defines a REPORT_ASSOCIATED_TEXT flag.
    None
}

pub(super) fn text_input_for_key_event(event: &KeyEvent) -> Option<String> {
    associated_text_for_key_event(event)
        .filter(|text| !text.is_empty())
        .or_else(|| text_input_for_key(event.code, event.modifiers))
}

pub(super) fn text_input_for_key(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
    let KeyCode::Char(c) = code else {
        return None;
    };

    if !modifiers_allow_printable_text(c, modifiers) {
        return None;
    }

    Some(shifted_printable_fallback(c, modifiers).to_string())
}

fn modifiers_allow_printable_text(c: char, modifiers: KeyModifiers) -> bool {
    if modifiers.intersects(KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META) {
        return false;
    }

    let has_control = modifiers.contains(KeyModifiers::CONTROL);
    let has_alt = modifiers.contains(KeyModifiers::ALT);
    match (has_control, has_alt) {
        (false, false) => true,
        // Some terminals report AltGr/layout-generated symbols as Ctrl+Alt plus the final
        // printable character. Preserve that character when it cannot be confused with normal
        // Ctrl/Alt letter shortcuts. If the terminal only reports the physical base key, we still
        // refuse to synthesize a layout-specific character we cannot know.
        (_, true) => is_layout_modified_text_char(c),
        (true, false) => false,
    }
}

fn is_layout_modified_text_char(c: char) -> bool {
    !c.is_control() && c != ' ' && !c.is_ascii_alphanumeric()
}

fn shifted_printable_fallback(c: char, modifiers: KeyModifiers) -> char {
    if modifiers.contains(KeyModifiers::SHIFT) && c.is_ascii_lowercase() {
        return c.to_ascii_uppercase();
    }

    c
}

pub(super) fn expand_paste_placeholders(app: &App, input: &str) -> String {
    expand_paste_placeholders_with(&app.pasted_contents, input)
}

pub(super) fn expand_paste_placeholders_with(pasted_contents: &[String], input: &str) -> String {
    let mut result = input.to_string();
    for (start, end, index) in paste_placeholder_spans(pasted_contents, input) {
        result.replace_range(start..end, &pasted_contents[index]);
    }
    result
}

#[path = "image_shortcuts.rs"]
mod image_shortcuts;
use image_shortcuts::{handle_inline_image_toggle_shortcut, visible_copy_shortcut_key};

use super::input_images::paste_placeholder;

#[cfg(test)]
mod terminal_control_sequence_tests;

#[cfg(test)]
mod ssh_loop_followup_tests;

#[path = "input_helpers_01.rs"]
mod queued_turns;

impl App {
    /// Expand paste placeholders in input with actual content
    pub(super) fn expand_paste_placeholders(&mut self, input: &str) -> String {
        expand_paste_placeholders(self, input)
    }
}
