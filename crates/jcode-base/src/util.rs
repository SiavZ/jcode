// Purpose: Preserve core utility exports and format the complete cause chain of provider and application errors.
// Invariants: Drop blank and consecutive duplicate causes and provide an explicit fallback for empty chains.
// Outbound module/file tree:
// crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/util.rs
// ├── ./crates/jcode-app-core/src/agent/{interrupts.rs, messages.rs, status.rs, tool_handoff.rs, tools.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs, events.rs, receive.rs, tool_round.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs, receive.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{delivery.rs} ./crates/jcode-app-core/src/overnight/{supervisor.rs}
// ├── ./crates/jcode-app-core/src/server/account_usage/{runtime_reply.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions.rs, client_completion.rs, client_lifecycle_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_settings.rs, client_transfer.rs, client_turn_controls.rs}
// ├── ./crates/jcode-app-core/src/server/{client_turn_runner.rs, comm_control_assigned.rs, input_shell_output.rs}
// ├── ./crates/jcode-app-core/src/server/{live_turn.rs, reload_handoff.rs, reload_recovery.rs, reload_recovery_turns.rs}
// ├── ./crates/jcode-app-core/src/server/{socket_endpoint.rs} ./crates/jcode-app-core/src/server/client_session/{restore.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{delivery.rs} ./crates/jcode-app-core/src/server/live_turn/{execution.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{settings.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{driver.rs, policy.rs}
// ├── ./crates/jcode-app-core/src/tool/{agentgrep.rs, bash.rs, bash_output.rs, batch.rs, bg.rs, client_approval.rs}
// ├── ./crates/jcode-app-core/src/tool/{codemode.rs, conversation_search.rs, edit.rs, read.rs, registry_dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_output.rs, tests_part_02.rs, write.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{args.rs} ./crates/jcode-app-core/src/tool/ambient/{tests.rs}
// ├── ./crates/jcode-app-core/src/tool/apply_patch/{report.rs} ./crates/jcode-app-core/src/tool/bg/{actions.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{transport.rs} ./crates/jcode-app-core/src/tool/read/{pdf.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/worker/{local.rs} ./crates/jcode-app-core/src/tool/selfdev/{status.rs}
// ├── ./crates/jcode-base/src/auth/{antigravity.rs, copilot_protocol.rs, google_oauth.rs}
// ├── ./crates/jcode-base/src/auth/antigravity/{login.rs} ./crates/jcode-base/src/auth/cursor/{direct.rs}
// ├── ./crates/jcode-base/src/auth/gemini/{login.rs} ./crates/jcode-base/src/auth/oauth/{claude_profile.rs}
// ├── ./crates/jcode-base/src/background/{adoption.rs, reconciliation.rs, registration.rs, reload.rs, stall_watchdog.rs}
// ├── ./crates/jcode-base/src/{lib.rs, platform.rs, prompt.rs} ./crates/jcode-base/src/memory/{retrieval.rs}
// ├── ./crates/jcode-base/src/provider/{antigravity.rs} ./crates/jcode-base/src/session/{metadata.rs}
// ├── ./crates/jcode-base/src/session/persistence/{save.rs} ./crates/jcode-base/src/session/render/{tools.rs}
// ├── ./crates/jcode-base/src/sidecar/{client.rs, response_helpers.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{transport.rs} ./crates/jcode-provider-cursor-runtime/src/{catalog.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{antigravity.rs, claude.rs, compatible.rs, native.rs, tools.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{http.rs, lib_provider_impl.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{catalog_fetch.rs, endpoints.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/{attempt.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_overnight.rs, commands_remote.rs, input.rs, input_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{input_submission_limits.rs, local.rs, model_context_compaction_retry.rs, observe.rs}
// ├── ./crates/jcode-tui/src/tui/app/{response_output.rs} ./crates/jcode-tui/src/tui/app/inline_interactive/{resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{shell_commands.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{input_dispatch.rs} ./crates/jcode-tui/src/tui/app/remote/key_handling/{rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{observe_tools.rs}
// ├── ./crates/jcode-tui/src/tui/dialog/{text.rs} ./crates/jcode-tui/src/tui/{ui_messages.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{swarm_notification.rs, tool_render_tests.rs} ./src/cli/auth_test/{tool_smoke.rs}
// └── ./src/cli/commands/{run_agent.rs}
pub use jcode_core::util::*;
pub use jcode_provider_core::http_error_body;

/// Run synchronous filesystem work or lock waits without holding a Tokio
/// worker. A worker stuck in a stalled `open` can leave the whole runtime with
/// no thread polling I/O, even while other workers are idle. A current-thread
/// runtime runs inline because block_in_place would panic.
pub fn run_blocking_io<R>(f: impl FnOnce() -> R) -> R {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(f)
        }
        _ => f(),
    }
}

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
