// Purpose: Resolve Claude instances and construct session, probe and one-shot arguments and environments.
// Invariants: Honor explicit launch overrides and preserve restrictive fallback for unknown permission modes.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/file_tool_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/host_file_rewind.rs
// └── crates/jcode-provider-claude-code-runtime/tests/sidecar.rs
//! Settings, instance resolution and the exact `claude` argv/env builder.

pub(crate) mod launch_args;
pub use launch_args::{
    PERMISSION_MODES, effective_permission_mode, normalize_permission_mode, parse_launch_args,
};

use std::collections::BTreeMap;
use std::path::PathBuf;

use jcode_provider_core::SessionLaunchContext;

pub use jcode_base::config::{
    ClaudeCodeConfig as ClaudeCodeSettings, ClaudeCodeInstanceConfig as ClaudeCodeInstance,
};

/// Effort levels accepted by `claude --effort`.
pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Settings JSON that disables user hooks for probe and one-shot children.
pub const DISABLE_HOOKS_SETTINGS: &str = r#"{"disableAllHooks":true}"#;

/// Env var naming the model of native subagents that name none themselves.
pub const SUBAGENT_MODEL_ENV: &str = "CLAUDE_CODE_SUBAGENT_MODEL";

/// Settings env that makes such a subagent run the session's current model.
/// `inherit` is the CLI's word for unset. The second one is for its Explore
/// agent, which else runs on Opus when the session's model is a larger one
/// (probe with 2.1.358, 2026-12-27).
const SUBAGENT_DEFAULTS: [(&str, &str); 2] = [
    (SUBAGENT_MODEL_ENV, "inherit"),
    ("CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP", "1"),
];

/// Settings JSON for the persistent child of `instance`.
///
/// It keeps claude-peers out. Its channel pushes need
/// `--dangerously-load-development-channels`, which a backend never has, so
/// its registration would be an inbox nobody reads, named after the agent of
/// whichever pane started the daemon. The jcode session runs its own
/// claude-peers server instead.
///
/// It also sets [`SUBAGENT_DEFAULTS`], because only a `--settings` env
/// outranks the one in the user's, project's and local Claude Code settings;
/// the child's process env does not. An instance's own value replaces the
/// default. A model named in the call or in the agent's definition still wins.
/// No other instance env is copied: argv is visible to other processes.
fn session_settings(instance: &ClaudeCodeInstance) -> String {
    serde_json::json!({
        "deniedMcpServers": [{"serverName": "claude-peers"}],
        "env": subagent_env(instance),
    })
    .to_string()
}

pub(crate) fn subagent_env(instance: &ClaudeCodeInstance) -> BTreeMap<&'static str, &str> {
    let own = |(key, default)| (key, instance.env.get(key).map_or(default, String::as_str));
    SUBAGENT_DEFAULTS.into_iter().map(own).collect()
}

/// Whether the instance's launch arguments bring their own `--settings`.
pub(crate) fn has_own_settings(launch_args: &[String]) -> bool {
    let mut args = launch_args.iter();
    args.any(|arg| arg == "--settings" || arg.starts_with("--settings="))
}

/// Claude Code 2.1 offers its todo tools only to models on its legacy list, so
/// a Claude 5 session can have none. Keep native TodoWrite compatible alongside
/// jcode's richer `todo`; native writes also feed the shared todo views.
/// Inherited or instance settings win.
pub const TODO_TOOL_ENV: &[(&str, &str)] = &[
    ("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1"),
    ("CLAUDE_CODE_ENABLE_TASKS", "0"),
];

/// Child default for a T3 Code session. The `local-agent` entrypoint turns on
/// the CLI's fork-subagent mode, which cannot run an `Agent` in the foreground.
/// Inherited or instance settings win.
pub const FOREGROUND_AGENT_ENV: (&str, &str) = ("CLAUDE_CODE_FORK_SUBAGENT", "0");

/// `--mcp-config` value that declares the in-process `jcode` SDK MCP server.
pub const JCODE_SDK_MCP_CONFIG: &str = r#"{"mcpServers":{"jcode":{"type":"sdk","name":"jcode"}}}"#;

/// Map a jcode reasoning effort onto a `--effort` level. `None` means "do not
/// pass the flag" (CLI default).
pub fn map_effort(effort: &str) -> Option<&'static str> {
    match effort.trim().to_ascii_lowercase().as_str() {
        "none" | "minimal" | "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "xhigh" => Some("xhigh"),
        "max" => Some("max"),
        _ => None,
    }
}

/// Strip jcode route prefixes from a model id.
pub fn normalize_model_id(model: &str) -> String {
    let model = model.trim();
    let model = model.strip_prefix("claude-code:").unwrap_or(model);
    model.trim().to_string()
}

/// Refuse an id with an account in front, as in `b:claude-opus-5`: the CLI has no
/// such model. A colon that belongs to the id is not an account.
pub(crate) fn refuse_account_in_model_id(
    settings: &ClaudeCodeSettings,
    model: &str,
) -> anyhow::Result<()> {
    if let Some((account, bare)) = model.split_once(':')
        && (settings.instance(account).is_some() || {
            let suffix = bare.trim().to_ascii_lowercase();
            let alias = suffix.strip_suffix("[1m]").unwrap_or(&suffix);
            suffix.starts_with("claude-")
                || matches!(alias, "opus" | "sonnet" | "haiku" | "fable" | "opusplan")
        })
    {
        anyhow::bail!(
            "Claude Code has no model '{model}'. Use 'claude-code:{bare}' and choose account '{account}' separately"
        );
    }
    Ok(())
}

/// How the child should open its Claude session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStart {
    /// Brand new session with a host-chosen UUID (`--session-id=<uuid>`).
    New(String),
    /// Continue an existing Claude session (`--resume=<id>`).
    Resume(String),
}

impl SessionStart {
    pub fn session_id(&self) -> &str {
        match self {
            Self::New(id) | Self::Resume(id) => id,
        }
    }
}

/// Everything needed to build the persistent child's argv.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub model: String,
    pub effort: Option<String>,
    pub permission_mode: String,
    pub setting_sources: Vec<String>,
    pub session: SessionStart,
    pub expose_mcp: bool,
    pub host_file_tools: Vec<String>,
    pub launch_args: Vec<String>,
    /// The jcode session's client MCP servers and tool env. A change restarts
    /// the child (resuming its Claude session) rather than editing it live.
    pub session_context: SessionLaunchContext,
}

impl SpawnSpec {
    /// Whether T3 Code hosts the session, so background agents go through its
    /// `delegate_task` and native ones run in the foreground.
    pub fn hosted_by_t3(&self) -> bool {
        // shortcut: keyed on the MCP server name, replace with a host opt-in when another host needs it
        self.session_context.mcp_servers.contains_key("t3-code")
    }
}

/// `--mcp-config` JSON: the in-process `jcode` SDK server when exposed, plus
/// the session's client servers, which Claude Code spawns and owns itself.
/// `None` when there is nothing to declare.
pub fn mcp_config(spec: &SpawnSpec) -> Option<String> {
    let mut servers = serde_json::Map::new();
    for (name, server) in &spec.session_context.mcp_servers {
        if name == crate::control::JCODE_MCP_SERVER {
            jcode_base::logging::warn(
                "Claude Code: skipping a session MCP server named `jcode`, which jcode reserves",
            );
            continue;
        }
        let mut server = server.clone();
        // The ACP host's instructions name these tools, so tool search must not
        // hide them behind deferred stubs. An explicit host setting wins.
        if let Some(entry) = server.as_object_mut() {
            entry.entry("alwaysLoad").or_insert(true.into());
        }
        servers.insert(name.clone(), server);
    }
    if spec.expose_mcp {
        servers.insert(
            crate::control::JCODE_MCP_SERVER.to_string(),
            serde_json::json!({"type": "sdk", "name": crate::control::JCODE_MCP_SERVER}),
        );
    }
    if servers.is_empty() {
        return None;
    }
    if servers.len() == 1 && spec.expose_mcp {
        return Some(JCODE_SDK_MCP_CONFIG.to_string());
    }
    Some(serde_json::json!({ "mcpServers": servers }).to_string())
}

/// [`build_instance_argv`] for an instance that sets no env of its own.
pub fn build_argv(spec: &SpawnSpec) -> Vec<String> {
    build_instance_argv(spec, &ClaudeCodeInstance::default())
}

/// Build the exact argv (without the binary) for the persistent child.
pub fn build_instance_argv(spec: &SpawnSpec, instance: &ClaudeCodeInstance) -> Vec<String> {
    let mut argv: Vec<String> = [
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();

    let sources: Vec<&str> = spec
        .setting_sources
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    argv.push(format!("--setting-sources={}", sources.join(",")));

    argv.push("--model".into());
    argv.push(spec.model.clone());

    // Bound the CLI-owned transcript; its default grows to nearly 1M tokens.
    if !spec
        .launch_args
        .iter()
        .any(|arg| arg == "--autocompact" || arg.starts_with("--autocompact="))
    {
        argv.push("--autocompact=300000".into());
    }

    // Unset, a stream-json child leaves Claude 5 thinking blocks empty, so
    // jcode (and ACP clients) would get no reasoning text.
    if !spec
        .launch_args
        .iter()
        .any(|arg| arg == "--thinking-display" || arg.starts_with("--thinking-display="))
    {
        argv.push("--thinking-display=summarized".into());
    }

    if let Some(effort) = spec.effort.as_deref().and_then(map_effort) {
        argv.push("--effort".into());
        argv.push(effort.into());
    }

    let mode = normalize_permission_mode(&spec.permission_mode);
    let mut launch_args =
        crate::file_tool_routing::launch_args(&spec.launch_args, &spec.host_file_tools);
    // Instance flags must not re-enable bypass after the host restricted this turn.
    if mode == "plan"
        || (mode != "bypassPermissions"
            && effective_permission_mode(mode, &launch_args) == "bypassPermissions")
    {
        let mut skip_value = false;
        launch_args.retain(|arg| {
            let value = skip_value;
            skip_value = arg == "--permission-mode";
            !value
                && !skip_value
                && !arg.starts_with("--permission-mode=")
                && arg != "--dangerously-skip-permissions"
        });
    }
    let user_sets_permission = launch_args.iter().any(|arg| {
        arg == "--permission-mode"
            || arg.starts_with("--permission-mode=")
            || arg == "--dangerously-skip-permissions"
    });
    if !user_sets_permission {
        argv.push("--permission-mode".into());
        argv.push(mode.into());
        if mode == "bypassPermissions" {
            argv.push("--allow-dangerously-skip-permissions".into());
        }
    }

    match &spec.session {
        SessionStart::Resume(id) => argv.push(format!("--resume={id}")),
        SessionStart::New(id) => argv.push(format!("--session-id={id}")),
    }

    // The CLI reads only the last `--settings`, so a user's own replaces ours.
    // The launch then adds the subagent model alone.
    if !has_own_settings(&spec.launch_args) {
        argv.push("--settings".into());
        argv.push(session_settings(instance));
    }

    if let Some(config) = mcp_config(spec) {
        argv.push("--mcp-config".into());
        argv.push(config);
    }

    argv.extend(launch_args);
    argv
}

/// Argv for the init-only identity probe (no prompt is ever written).
pub fn build_probe_argv(setting_sources: &[String]) -> Vec<String> {
    let sources: Vec<&str> = setting_sources
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    vec![
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--input-format".into(),
        "stream-json".into(),
        format!("--setting-sources={}", sources.join(",")),
        "--settings".into(),
        DISABLE_HOOKS_SETTINGS.into(),
        "--no-session-persistence".into(),
        "--strict-mcp-config".into(),
    ]
}

/// Argv for one-shot text generation (`complete_simple`).
pub fn build_oneshot_argv(model: &str, system: &str) -> Vec<String> {
    let mut argv: Vec<String> = vec![
        "-p".into(),
        "--output-format".into(),
        "json".into(),
        "--tools".into(),
        String::new(),
        "--disable-slash-commands".into(),
        "--strict-mcp-config".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--settings".into(),
        DISABLE_HOOKS_SETTINGS.into(),
        "--no-session-persistence".into(),
        "--model".into(),
        model.into(),
    ];
    if !system.trim().is_empty() {
        argv.push("--system-prompt".into());
        argv.push(system.into());
    }
    argv
}

/// Environment additions for a child of `instance`. `HOME` is never set:
/// overriding it breaks the macOS keychain lookup Claude Code relies on.
pub fn instance_env(instance: &ClaudeCodeInstance) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = instance
        .env
        .iter()
        .filter(|(key, _)| {
            let keep = key.as_str() != "HOME" && key.as_str() != "CLAUDE_CONFIG_DIR";
            if !keep {
                jcode_base::logging::warn(&format!(
                    "Claude Code instance '{}': ignoring env override for {key}",
                    instance.id
                ));
            }
            keep
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(home) = instance.resolved_home() {
        env.push((
            "CLAUDE_CONFIG_DIR".into(),
            home.to_string_lossy().into_owned(),
        ));
    }
    env.push(("CLAUDE_CODE_ENTRYPOINT".into(), "sdk-ts".into()));
    env
}

/// Whether a session tool-env key may reach the Claude Code child. Keys that
/// steer Claude Code's own home, login or endpoint stay with the instance.
pub fn is_session_env_passthrough(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper != "HOME" && !upper.starts_with("CLAUDE_") && !upper.starts_with("ANTHROPIC_")
}

/// Apply [`instance_env`] to `command`. An inherited `CLAUDE_CONFIG_DIR` is
/// dropped first, so an instance without `home` uses the CLI default login
/// like `jcode login` does.
pub fn apply_instance_env(command: &mut tokio::process::Command, instance: &ClaudeCodeInstance) {
    command.env_remove("CLAUDE_CONFIG_DIR");
    if instance.jcode_account.is_some() {
        // An API key outranks CLAUDE_CODE_OAUTH_TOKEN in the CLI.
        command.env_remove("ANTHROPIC_API_KEY");
        command.env_remove("ANTHROPIC_AUTH_TOKEN");
    }
    command.envs(instance_env(instance));
    // Only the persistent child has a host that answers refresh requests.
    command.env_remove("CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH");
}

/// Env var through which a jcode account's OAuth token reaches the CLI.
pub const OAUTH_TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

/// `instance` with its jcode account's current token in `env` (a no-op for
/// instances that own their login).
pub async fn with_account_token(
    mut instance: ClaudeCodeInstance,
) -> anyhow::Result<ClaudeCodeInstance> {
    if let Some(label) = instance.jcode_account.clone() {
        let token = jcode_base::auth::claude_code::fresh_access_token_for_account(&label)
            .await
            .map_err(|err| anyhow::anyhow!("Claude account '{label}' for Claude Code: {err:#}"))?;
        instance.env.insert(OAUTH_TOKEN_ENV.to_string(), token);
    }
    Ok(instance)
}

/// Same login and launch options, ignoring the (rotating) account token.
pub fn same_account(a: &ClaudeCodeInstance, b: &ClaudeCodeInstance) -> bool {
    let without_token = |i: &ClaudeCodeInstance| {
        let mut env = i.env.clone();
        env.remove(OAUTH_TOKEN_ENV);
        env
    };
    a.resolved_home() == b.resolved_home()
        && a.jcode_account == b.jcode_account
        && without_token(a) == without_token(b)
        && a.launch_args == b.launch_args
}

/// Extra env for the identity probe so it never connects to remote MCP or IDEs.
pub fn probe_env_extras() -> Vec<(String, String)> {
    vec![
        ("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into()),
        ("CLAUDE_CODE_AUTO_CONNECT_IDE".into(), "0".into()),
        ("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL".into(), "1".into()),
    ]
}

/// Look up an instance by id within the settings.
pub fn find_instance(settings: &ClaudeCodeSettings, id: &str) -> Option<ClaudeCodeInstance> {
    settings.instance(id)
}

/// Resolved `CLAUDE_CONFIG_DIR` for an instance id (None = CLI default home).
pub fn resolved_home(settings: &ClaudeCodeSettings, id: &str) -> Option<PathBuf> {
    settings.instance(id).and_then(|i| i.resolved_home())
}

/// User-facing login command for an instance.
pub fn login_command(binary: &str, instance: &ClaudeCodeInstance) -> String {
    if let Some(label) = &instance.jcode_account {
        return format!("/accounts claude login (re-login account `{label}`)");
    }
    match instance.resolved_home() {
        Some(home) => format!("CLAUDE_CONFIG_DIR={} {binary} auth login", home.display()),
        None => format!("{binary} auth login"),
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
