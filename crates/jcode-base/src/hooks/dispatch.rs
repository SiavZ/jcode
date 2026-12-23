// Purpose: Discover plugin commands once and run observers or pre-tool checks alongside native hooks.
// Invariants: Capture context before dispatch, keep the first denial and discard rewrites whenever execution is blocked.
// Outbound module/file tree:
// crates/jcode-base/src/hooks/dispatch.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks/observers.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/hooks/dispatch.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/observer_dispatch_tests.rs
// ├── crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs
// └── crates/jcode-base/src/hooks_tests.rs
use super::*;

pub struct PreparedHooks {
    plugin: Vec<plugin_hooks::CommandHook>,
}

pub fn prepare_hooks(event: &str, cwd: Option<&str>) -> Option<PreparedHooks> {
    let plugin = plugin_hooks::commands_for_dir(event, cwd);
    (hook_configured(event) || !plugin.is_empty()).then_some(PreparedHooks { plugin })
}

pub fn dispatch_observer(event: HookEvent) {
    PreparedHooks {
        plugin: plugin_hooks::commands(&event),
    }
    .dispatch_observer(event);
}

pub async fn run_pre_tool_gate(
    session_id: &str,
    working_dir: Option<&str>,
    tool_name: &str,
    input: &str,
) -> GateOutcome {
    match prepare_hooks("pre_tool", working_dir) {
        Some(hooks) => {
            hooks
                .run_pre_tool_gate(session_id, working_dir, tool_name, input)
                .await
        }
        None => GateOutcome::allow(),
    }
}

impl PreparedHooks {
    /// Fire an observer hook for `event` if one is configured.
    ///
    /// Detached and fire-and-forget: failures are logged, never propagated, and
    /// the hook process cannot block the agent.
    pub fn dispatch_observer(self, mut event: HookEvent) {
        // Queue the captured worker metadata before lifecycle cleanup forgets it.
        context::capture_event_context(&mut event);
        plugin_hooks::observe(&event, self.plugin);
        let command_lines = hook_commands(event.event);
        if command_lines.is_empty() {
            return;
        }
        let event_name = event.event;
        for command_line in command_lines {
            match build_hook_process(&command_line, &event) {
                Ok(mut cmd) => {
                    cmd.stdin(if event.stdin_json.is_some() {
                        std::process::Stdio::piped()
                    } else {
                        std::process::Stdio::null()
                    })
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                    match crate::platform::spawn_detached_without_console_window(&mut cmd) {
                        Ok(mut child) => {
                            if let (Some(json), Some(mut stdin)) =
                                (event.stdin_json.clone(), child.stdin.take())
                                && let Err(error) = std::thread::Builder::new()
                                    .name("jcode-hook-stdin".into())
                                    .spawn(move || {
                                        use std::io::Write;
                                        if let Err(error) = stdin.write_all(json.as_bytes()) {
                                            crate::logging::debug(&format!(
                                                "Hook stdin write failed: {error}"
                                            ));
                                        }
                                    })
                            {
                                crate::logging::debug(&format!(
                                    "Hook stdin thread failed: {error}"
                                ));
                            }
                            crate::platform::reap_detached(child);
                            crate::logging::debug(&format!(
                                "Hook '{event_name}' dispatched to '{command_line}' (session={:?})",
                                event.session_id
                            ));
                        }
                        Err(error) => crate::logging::warn(&format!(
                            "Hook '{event_name}' command '{command_line}' failed to start: {error}"
                        )),
                    }
                }
                Err(error) => crate::logging::warn(&format!(
                    "Hook '{event_name}' command '{command_line}' is invalid: {error}"
                )),
            }
        }
    }

    /// Run the `pre_tool` gate hook for a tool call, if configured.
    ///
    /// The hook receives `JCODE_HOOK_TOOL_NAME` plus the full tool input JSON on
    /// stdin (and truncated in `JCODE_HOOK_TOOL_INPUT`). Contract:
    ///
    /// - exit 0: allow the tool call, optionally with a JSON object on stdout
    ///   (see [`parse_gate_stdout`]) that can deny, rewrite input, or add context
    /// - exit 2: block it; stderr becomes the error shown to the model
    /// - anything else (other exits, timeout, spawn failure): fail open
    pub async fn run_pre_tool_gate(
        self,
        session_id: &str,
        working_dir: Option<&str>,
        tool_name: &str,
        tool_input_json: &str,
    ) -> GateOutcome {
        let command_lines = hook_commands("pre_tool");
        let mut outcome = GateOutcome::allow();
        let mut event = HookEvent::new("pre_tool")
            .session_id(session_id)
            .field("TOOL_NAME", tool_name)
            .field(
                "TOOL_INPUT",
                truncate_bytes(tool_input_json, TOOL_INPUT_ENV_LIMIT),
            );
        if let Some(cwd) = working_dir {
            event = event.cwd(cwd);
        }
        context::capture_event_context(&mut event);

        let decision = plugin_hooks::gate_commands(self.plugin, &event, tool_input_json).await;
        match decision {
            GateDecision::Rewrite { input } => outcome.updated_input = Some(input),
            GateDecision::Block { reason } => outcome.decision = GateDecision::Block { reason },
            GateDecision::Allow => {}
        }

        let mut current_input = match &outcome.updated_input {
            Some(input) => input.to_string(),
            None => tool_input_json.to_string(),
        };
        for command_line in command_lines {
            for (key, value) in &mut event.fields {
                if *key == "TOOL_INPUT" {
                    *value = truncate_bytes(&current_input, TOOL_INPUT_ENV_LIMIT).to_string();
                }
            }
            let verdict =
                run_pre_tool_command(&command_line, &event, tool_name, &current_input).await;
            if let Some(reason) = verdict.block {
                if outcome.decision == GateDecision::Allow {
                    outcome.decision = GateDecision::Block { reason };
                }
            } else if outcome.decision == GateDecision::Allow
                && let Some(updated) = verdict.updated_input
            {
                current_input = updated.to_string();
                outcome.updated_input = Some(updated);
            }
            if let Some(context) = verdict.context {
                outcome.additional_context.push(context);
            }
        }
        if outcome.decision != GateDecision::Allow {
            outcome.updated_input = None;
        }
        outcome
    }
}
