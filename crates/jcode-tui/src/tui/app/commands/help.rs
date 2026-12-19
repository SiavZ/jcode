// Purpose: Handle /cancel, /help, /keys, /model-status, /diff and /log mark, including cancel of in-flight turns and pending retries.
// Invariants: Cancel only flags the running turn or clears a pending retry and reports when nothing is in progress, and unknown diff modes yield a usage error.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/help.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// └── external: chrono [runtime]
use super::*;

/// `/cancel` (and `/stop`) interrupt the in-flight turn, mirroring Ctrl+C
/// while processing. The command has long been registered and advertised by
/// interactive prompts, but had no top-level dispatch, so typing it outside a
/// pending prompt fell through to skill parsing and produced
/// "Unknown skill: /cancel" (issue #496).
pub(in crate::tui::app) fn handle_cancel_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/cancel" && trimmed != "/stop" {
        return false;
    }

    let pending_retry = app.rate_limit_reset.is_some() && app.rate_limit_pending_message.is_some();
    if app.is_processing {
        app.cancel_requested = true;
        app.interleave_message = None;
        app.interleave_images.clear();
        app.pending_soft_interrupts.clear();
        app.pending_soft_interrupt_requests.clear();
        if app.cancel_overnight_for_interrupt() {
            app.set_status_notice("Interrupting... Overnight cancelled");
        } else {
            app.set_status_notice("Interrupting...");
        }
    } else if pending_retry {
        app.clear_pending_remote_retry();
        if matches!(app.status, ProcessingStatus::WaitingForNetwork { .. }) {
            app.status = ProcessingStatus::Idle;
            app.status_detail = None;
        }
        app.set_status_notice("Pending retry cancelled");
    } else {
        app.push_display_message(DisplayMessage::system(
            "Nothing to cancel: no prompt or operation is in progress.".to_string(),
        ));
    }
    true
}

pub(in crate::tui::app) fn handle_help_command(app: &mut App, trimmed: &str) -> bool {
    if let Some(topic) = trimmed
        .strip_prefix("/help ")
        .or_else(|| trimmed.strip_prefix("/? "))
    {
        if let Some(help) = app.command_help(topic) {
            app.push_display_message(DisplayMessage::system(help));
        } else {
            app.push_display_message(DisplayMessage::error(format!(
                "Unknown command '{}'. Use /help to list commands.",
                topic.trim()
            )));
        }
        return true;
    }

    if trimmed == "/help" || trimmed == "/?" || trimmed == "/commands" {
        app.help_scroll = Some(0);
        return true;
    }

    false
}

/// `/keys` shows the keymap diagnostics: detected terminal, discovered terminal
/// and macOS shortcuts, and any conflicts with jcode's own keybindings.
/// `/keys refresh` forces a fresh scan of the machine (otherwise a cached
/// snapshot up to a day old is reused).
pub(in crate::tui::app) fn handle_keys_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = slash_command_rest(trimmed, "/keys")
        .or_else(|| slash_command_rest(trimmed, "/keybindings"))
    else {
        return false;
    };

    let force_refresh = matches!(rest.trim(), "refresh" | "rescan" | "reload");
    let snapshot = if force_refresh {
        crate::setup_hints::keymap::refresh_and_save()
    } else {
        crate::setup_hints::keymap::snapshot_cached_or_refresh()
    };

    let cfg = crate::config::config();
    let report = crate::setup_hints::keymap::render_report(&cfg.keybindings, &snapshot);
    app.push_display_message(DisplayMessage::system(report));

    if let Some(status) =
        crate::setup_hints::keymap::render_status_line(&cfg.keybindings, &snapshot)
    {
        app.set_status_notice(status);
    } else {
        app.set_status_notice("No keybinding conflicts detected");
    }
    true
}

pub(in crate::tui::app) fn handle_model_status_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = slash_command_rest(trimmed, "/provider-test-coverage")
        .or_else(|| slash_command_rest(trimmed, "/model-status"))
    else {
        return false;
    };

    if rest.trim().is_empty() {
        app.model_status_content = build_provider_test_coverage_summary();
        app.model_status_scroll = Some(0);
        return true;
    }

    let mut parts = rest.split_whitespace();
    let provider = parts
        .next()
        .map(str::to_string)
        .unwrap_or_else(|| app.provider_name().to_string());
    let explicit_model = parts.collect::<Vec<_>>().join(" ");
    let model = if explicit_model.trim().is_empty() {
        app.provider_model()
    } else {
        explicit_model
    };

    app.model_status_content = build_model_status_report(&provider, &model);
    app.model_status_scroll = Some(0);
    true
}

/// Parse an explicit diff-mode name accepted by `/diff <mode>`. Returns `None`
/// for unrecognized values so the caller can report a usage error.
pub(super) fn parse_diff_mode_name(value: &str) -> Option<crate::config::DiffDisplayMode> {
    use crate::config::DiffDisplayMode;
    match value.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "hide" | "hidden" => Some(DiffDisplayMode::Off),
        "inline" | "on" => Some(DiffDisplayMode::Inline),
        "full" | "full-inline" | "full_inline" | "fullinline" | "inline-full" => {
            Some(DiffDisplayMode::FullInline)
        }
        "file" | "fullfile" | "full-file" => Some(DiffDisplayMode::File),
        _ => None,
    }
}

fn apply_diff_mode(app: &mut App, mode: crate::config::DiffDisplayMode) {
    app.diff_mode = mode;
    if !app.diff_pane_visible() {
        app.diff_pane_focus = false;
    }
    app.set_status_notice(format!("Diffs: {}", app.diff_mode.label()));
}

pub(in crate::tui::app) fn handle_diff_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = slash_command_rest(trimmed, "/diff") else {
        return false;
    };
    let arg = rest.trim();

    if arg.is_empty() || arg.eq_ignore_ascii_case("cycle") || arg.eq_ignore_ascii_case("next") {
        let next = app.diff_mode.cycle();
        apply_diff_mode(app, next);
        return true;
    }

    if arg.eq_ignore_ascii_case("status") {
        app.push_display_message(DisplayMessage::system(format!(
            "Diff mode: {} (use /diff [off|inline|full|file] or /diff to cycle)",
            app.diff_mode.label()
        )));
        return true;
    }

    match parse_diff_mode_name(arg) {
        Some(mode) => apply_diff_mode(app, mode),
        None => app.push_display_message(DisplayMessage::error(
            "Usage: /diff [off|inline|full|file|cycle|status]".to_string(),
        )),
    }
    true
}

pub(in crate::tui::app) fn handle_log_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = slash_command_rest(trimmed, "/log") else {
        return false;
    };

    let mut parts = rest.splitn(2, char::is_whitespace);
    let subcommand = parts.next().unwrap_or("");
    let note = parts.next().unwrap_or("").trim();

    if subcommand != "mark" {
        app.push_display_message(DisplayMessage::error("Usage: /log mark [note]".to_string()));
        return true;
    }

    let marker_id = format!(
        "logmark-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S%.3f")
    );
    let working_dir = active_working_dir(app)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let note_for_log = if note.is_empty() { "(none)" } else { note };

    crate::logging::info(&format!(
        "JCODE_LOG_MARK id={} session={} provider={} model={} cwd={} note={}",
        marker_id,
        app.session.id,
        app.provider_name(),
        app.provider_model(),
        working_dir,
        note_for_log
    ));

    let mut message = format!(
        "Log mark written: {}\n\nAgents can search ~/.jcode/logs/ for JCODE_LOG_MARK or this marker id.",
        marker_id
    );
    if !note.is_empty() {
        message.push_str(&format!("\n\nNote: {}", note));
    }
    app.push_display_message(DisplayMessage::system(message));
    app.set_status_notice(format!("Log mark {}", marker_id));
    true
}

fn build_model_status_report(provider_query: &str, model_query: &str) -> String {
    crate::live_tests::format_provider_test_coverage_report(provider_query, model_query, None)
}

fn build_provider_test_coverage_summary() -> String {
    match crate::live_tests::load_coverage(None) {
        Ok((coverage, path)) => {
            let summary = crate::live_tests::strict_live_provider_model_coverage_summary(
                &coverage,
                path.display().to_string(),
            );
            // 0 = no per-pair cap: the overlay scrolls, so show every pair.
            crate::live_tests::format_strict_live_provider_model_coverage_summary(&summary, 0)
        }
        Err(err) => {
            let mut out = String::new();
            out.push_str("Live provider/model E2E coverage\n");
            out.push_str("Status: no verification ledger found on this install\n");
            out.push_str(&format!("Ledger error: {err}\n"));
            out
        }
    }
}
