//! Purpose: Discover enabled plugin command hooks and adapt their execution to native hook outcomes.
//! Invariants: Discovery is inert and scoped to enabled plugin roots; execution uses the bounded owned-process runner.
//! Outbound module/file tree:
//! crates/jcode-base/src/hooks/plugin_hooks.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/hooks/context.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/discovery.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/observers.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/tests.rs
//! ├── crates/jcode-base/src/hooks/process.rs
//! ├── crates/jcode-base/src/hooks/types.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/plugin.rs
//! ├── external: jcode_env [runtime]
//! ├── external: regex [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: windows_sys [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/hooks/plugin_hooks.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/hooks/dispatch.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/discovery.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/observer_tests.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/observers.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
//! └── crates/jcode-base/src/hooks/plugin_hooks/tests.rs
use super::context;
use super::types::{GateDecision, HookEvent};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod discovery;
mod observers;
use discovery::load_root;
pub(super) use observers::observe;

#[derive(Debug, Clone)]
pub(super) struct CommandHook {
    event: String,
    command: String,
    args: Option<Vec<String>>,
    root: PathBuf,
    // Parsing alone is inert; production discovery binds the registry identity
    // before execution. Never derive a persistent identity from a cache path.
    plugin: Option<crate::plugin::PluginRoot>,
    matcher: Option<regex::Regex>,
    timeout: Duration,
}

pub(super) fn supported(event: &str) -> bool {
    matches!(
        event,
        "session_start" | "session_end" | "pre_tool" | "post_tool"
    )
}

fn claude_event(event: &str) -> Option<&'static str> {
    match event {
        "session_start" => Some("SessionStart"),
        "session_end" => Some("SessionEnd"),
        "pre_tool" => Some("PreToolUse"),
        "post_tool" => Some("PostToolUse"),
        _ => None,
    }
}

fn load_plugin(plugin: &crate::plugin::PluginRoot) -> (Vec<CommandHook>, Vec<String>) {
    let (mut hooks, diagnostics) = load_root(&plugin.root);
    for hook in &mut hooks {
        hook.plugin = Some(plugin.clone());
    }
    (hooks, diagnostics)
}

#[cfg(test)]
fn configured(event: &str, cwd: &str) -> bool {
    !commands_for_dir(event, Some(cwd)).is_empty()
}

pub(super) fn commands(event: &HookEvent) -> Vec<CommandHook> {
    commands_for_dir(event.event, event.cwd.as_deref())
}

pub(super) fn commands_for_dir(event: &str, cwd: Option<&str>) -> Vec<CommandHook> {
    if context::hooks_suppressed() || !supported(event) {
        return Vec::new();
    }
    // Never guess the daemon's cwd for a project-scoped event.
    let Some(cwd) = cwd else {
        return Vec::new();
    };
    let mut commands = Vec::new();
    for plugin in crate::plugin::enabled_plugins_for_dir(Path::new(cwd)) {
        let (hooks, diagnostics) = load_plugin(&plugin);
        for diagnostic in diagnostics {
            crate::logging::warn(&format!("Plugin {} hooks: {diagnostic}", plugin.name));
        }
        commands.extend(
            hooks
                .into_iter()
                .filter(|h| Some(h.event.as_str()) == claude_event(event)),
        );
    }
    commands
}

fn enabled(hook: &CommandHook, event: &HookEvent) -> bool {
    if context::hooks_suppressed() {
        return false;
    }
    let Some(plugin) = &hook.plugin else {
        return true;
    };
    let Some(cwd) = event.cwd.as_deref() else {
        return false;
    };
    crate::plugin::enabled_plugins_for_dir(Path::new(cwd))
        .iter()
        .any(|root| {
            root.name == plugin.name
                && root.marketplace == plugin.marketplace
                && root.scope == plugin.scope
                && root.root == plugin.root
        })
}

fn payload(event: &HookEvent, input: Option<&str>) -> Value {
    let mut value = json!({"hook_event_name": claude_event(event.event), "session_id": event.session_id, "cwd": event.cwd});
    for (key, text) in &context::effective_fields(event) {
        let key = key.to_ascii_lowercase();
        value[&key] = if key == "tool_input" {
            serde_json::from_str(text).unwrap_or(Value::Null)
        } else {
            Value::String(text.clone())
        };
    }
    if let Some(input) = input {
        value["tool_input"] = serde_json::from_str(input).unwrap_or(Value::Null);
    }
    if let Some((input, response)) = &event.plugin_tool_payload {
        value["tool_input"] = input.clone();
        value["tool_response"] = response.clone();
    }
    if let Some(tool) = value["tool_name"].as_str() {
        value["tool_name"] = Value::String(claude_tool_name(tool).to_owned());
    }
    value
}

fn claude_tool_name(tool: &str) -> &str {
    match tool {
        "bash" => "Bash",
        "read" => "Read",
        "write" => "Write",
        "edit" => "Edit",
        "webfetch" => "WebFetch",
        _ => tool,
    }
}

fn expand_plugin_paths(text: &str, root: &Path, data: Option<&Path>) -> String {
    static VARIABLES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{CLAUDE_PLUGIN_(?:ROOT|DATA)\}|\$CLAUDE_PLUGIN_(?:ROOT|DATA)\b")
            .expect("valid plugin variable pattern")
    });
    // Substitute once. A path containing '$' or '${...}' is literal data, not
    // another expansion pass, and direct-exec arguments are never shell parsed.
    VARIABLES
        .replace_all(text, |captures: &regex::Captures<'_>| match &captures[0] {
            "${CLAUDE_PLUGIN_ROOT}" | "$CLAUDE_PLUGIN_ROOT" => root.to_string_lossy().into_owned(),
            _ => data
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| captures[0].to_owned()),
        })
        .into_owned()
}

async fn execute(
    hook: &CommandHook,
    event: &HookEvent,
    input: Option<&str>,
) -> Option<std::process::Output> {
    if !enabled(hook, event) {
        return None;
    }
    let tool = event
        .fields
        .iter()
        .find(|(key, _)| *key == "TOOL_NAME")
        .map(|(_, value)| value.as_str())
        .unwrap_or("");
    if hook
        .matcher
        .as_ref()
        .is_some_and(|m| !m.is_match(tool) && !m.is_match(claude_tool_name(tool)))
    {
        return None;
    }
    let data = match hook
        .plugin
        .as_ref()
        .map(crate::plugin::prepare_data_dir)
        .transpose()
    {
        Ok(data) => data,
        Err(error) => {
            crate::logging::warn(&format!("Plugin {} data directory: {error:#}", hook.event));
            return None;
        }
    };
    let mut cmd = if let Some(args) = &hook.args {
        let mut cmd = jcode_env::command(expand_plugin_paths(
            &hook.command,
            &hook.root,
            data.as_deref(),
        ));
        cmd.args(
            args.iter()
                .map(|arg| expand_plugin_paths(arg, &hook.root, data.as_deref())),
        );
        cmd
    } else {
        #[cfg(unix)]
        {
            let mut cmd = jcode_env::command("/bin/sh");
            cmd.arg("-c").arg(&hook.command);
            cmd
        }
        #[cfg(windows)]
        {
            let mut cmd = jcode_env::command("cmd.exe");
            cmd.arg("/D").arg("/S").arg("/C").arg(&hook.command);
            cmd
        }
    };
    context::apply_event_env(&mut cmd, event);
    cmd.env("CLAUDE_PLUGIN_ROOT", &hook.root);
    if let Some(cwd) = &event.cwd {
        cmd.current_dir(cwd);
    }
    context::apply_current_client_terminal_env(&mut cmd);
    if let Some(data) = &data {
        // Override a daemon/terminal's stale value with this hook's identity.
        cmd.env("CLAUDE_PLUGIN_DATA", data);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let input = payload(event, input).to_string();
    let output = if event.event == "pre_tool" {
        super::process::run_with_limit(
            cmd,
            input.as_bytes(),
            hook.timeout,
            super::STRUCTURED_OUTPUT_LIMIT,
        )
        .await
    } else {
        super::process::run(cmd, input.as_bytes(), hook.timeout).await
    };
    match output {
        Ok(output) => Some(output),
        other => {
            crate::logging::warn(&format!("Plugin hook {} failed: {other:?}", hook.event));
            None
        }
    }
}

pub(super) async fn gate_commands(
    hooks: Vec<CommandHook>,
    event: &HookEvent,
    input: &str,
) -> GateDecision {
    let mut current = input.to_owned();
    let mut rewritten = None;
    let mut event = event.clone();
    for hook in hooks {
        if let Some(output) = execute(&hook, &event, Some(&current)).await {
            if output.status.code() == Some(2) {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return GateDecision::Block {
                    reason: context::truncate_bytes(stderr.trim(), context::BLOCK_REASON_LIMIT)
                        .to_owned(),
                };
            }
            if output.status.success() && output.stdout.len() > super::STRUCTURED_OUTPUT_LIMIT {
                return GateDecision::Block {
                    reason: "pre_tool hook output exceeded the structured output limit".into(),
                };
            }
            if output.status.success()
                && let Ok(value) = serde_json::from_slice::<Value>(&output.stdout)
            {
                if value["decision"] == "block" || value["continue"] == false {
                    return GateDecision::Block {
                        reason: context::truncate_bytes(
                            value["reason"]
                                .as_str()
                                .or_else(|| value["stopReason"].as_str())
                                .unwrap_or("blocked by plugin hook"),
                            context::BLOCK_REASON_LIMIT,
                        )
                        .to_owned(),
                    };
                }
                let specific = &value["hookSpecificOutput"];
                if specific["permissionDecision"] == "deny" {
                    return GateDecision::Block {
                        reason: context::truncate_bytes(
                            specific["permissionDecisionReason"]
                                .as_str()
                                .unwrap_or("blocked by plugin hook"),
                            context::BLOCK_REASON_LIMIT,
                        )
                        .to_owned(),
                    };
                }
                if specific["permissionDecision"] == "ask" {
                    // There is no interactive permission prompt at this seam.
                    // Do not silently convert an explicit ask to permission.
                    return GateDecision::Block {
                        reason: specific["permissionDecisionReason"]
                            .as_str()
                            .unwrap_or("plugin hook requires user approval (ask is not supported)")
                            .to_owned(),
                    };
                }
                if let Some(input) = specific.get("updatedInput") {
                    if input.is_object() {
                        current = input.to_string();
                        event.fields.retain(|(key, _)| *key != "TOOL_INPUT");
                        event = event.field("TOOL_INPUT", super::truncate_tool_input(&current));
                        rewritten = Some(input.clone());
                    } else {
                        return GateDecision::Block {
                                reason: "plugin hook updatedInput must be an object; refusing unapplied rewrite".into(),
                            };
                    }
                }
            }
        }
    }
    rewritten.map_or(GateDecision::Allow, |input| GateDecision::Rewrite { input })
}

#[cfg(all(test, unix))]
#[path = "plugin_hooks/qualification_tests.rs"]
mod qualification_tests;

#[cfg(all(test, unix))]
mod tests;
