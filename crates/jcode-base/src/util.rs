// Purpose: Preserve core utility exports and format the complete cause chain of provider and application errors.
// Invariants: Drop blank and consecutive duplicate causes and provide an explicit fallback for empty chains.
// Outbound module/file tree:
// crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/util.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/mobile_push/delivery.rs
// ├── crates/jcode-app-core/src/overnight/supervisor.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/apply_patch/report.rs
// ├── crates/jcode-app-core/src/tool/batch.rs
// ├── crates/jcode-app-core/src/tool/bg/actions.rs
// ├── crates/jcode-app-core/src/tool/codemode.rs
// ├── crates/jcode-app-core/src/tool/edit.rs
// ├── crates/jcode-app-core/src/tool/read.rs
// ├── crates/jcode-app-core/src/tool/read/pdf.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_output.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/tests_part_02.rs
// ├── crates/jcode-app-core/src/tool/write.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/auth/cursor/direct.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/google_oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/stall_watchdog.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/session/metadata.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/compatible.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/shell_commands.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// └── crates/jcode-tui/src/tui/dialog/text.rs
pub use jcode_core::util::*;
pub use jcode_provider_core::http_error_body;

/// Format an anyhow error including its full cause chain.
///
/// This preserves actionable upstream details such as HTTP status/body instead of
/// only showing the outermost context message.
pub fn format_error_chain(err: &anyhow::Error) -> String {
    let mut parts = Vec::new();
    for cause in err.chain() {
        let text = cause.to_string();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if parts.last().is_some_and(|prev: &String| prev == trimmed) {
            continue;
        }
        parts.push(trimmed.to_string());
    }

    match parts.len() {
        0 => "unknown error".to_string(),
        1 => parts.remove(0),
        _ => parts.join(": "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_error_chain_includes_nested_causes() {
        let err =
            anyhow::anyhow!("HTTP 400: invalid argument").context("Gemini generateContent failed");
        assert_eq!(
            format_error_chain(&err),
            "Gemini generateContent failed: HTTP 400: invalid argument"
        );
    }

    #[test]
    fn test_format_error_chain_deduplicates_repeated_messages() {
        let err = anyhow::anyhow!("same").context("same");
        assert_eq!(format_error_chain(&err), "same");
    }
}
