// Purpose: Define the global jcode flags and re-export the subcommand argument types.
// Invariants: Flag names, conflicts and help text are the public CLI contract. An agent profile cannot be combined with resume.
// Outbound module/file tree:
// src/cli/args.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── external: clap [runtime]
// ├── external: std [runtime]
// ├── src/cli/args/account.rs
// ├── src/cli/args/build_store.rs
// ├── src/cli/args/cloud_commands.rs
// ├── src/cli/args/cloud_env.rs
// ├── src/cli/args/cloud_ephemeral.rs
// ├── src/cli/args/cloud_runtime.rs
// ├── src/cli/args/cloud_sessions.rs
// ├── src/cli/args/command.rs
// ├── src/cli/args/command_options.rs
// ├── src/cli/args/google.rs
// ├── src/cli/args/mcp.rs
// ├── src/cli/args/plugin.rs
// ├── src/cli/args/restart.rs
// ├── src/cli/args/server.rs
// ├── src/cli/args/telemetry_mobile.rs
// ├── src/cli/args/tests.rs
// ├── src/cli/args/trust.rs
// ├── src/cli/args/trust_tests.rs
// ├── src/cli/args/value_enums.rs
// ├── src/cli/args_management.rs
// └── src/cli/provider_init.rs
use clap::{Parser, Subcommand};

use super::provider_init::ProviderChoice;

mod account;
mod build_store;
mod command;
mod command_options;
mod server;
pub(crate) use account::AccountCommand;
pub(crate) use command::Command;
pub(crate) use command_options::{
    AuthTestArgs, CompanionArgs, ProviderDoctorArgs, ProviderTestCoverageArgs, ReplayArgs,
};
pub(crate) use server::ServerCommand;

mod cloud_env;
pub(crate) mod plugin;
pub(crate) use cloud_env::CloudEnvCommand;
mod cloud_ephemeral;
mod cloud_runtime;
mod google;
mod mcp;
mod trust;
pub(crate) use cloud_ephemeral::CloudEphemeralCommand;
pub(crate) use cloud_runtime::CloudRuntimeCommand;
#[allow(unused_imports)]
pub(crate) use google::{GoogleAccessTierArg, GoogleLoginArgs};
pub(crate) use mcp::McpCommand;
pub(crate) use trust::{TrustCommand, TrustScopeArg};

mod telemetry_mobile;
pub(crate) use telemetry_mobile::{MobileCommand, MobileMessagesState, TelemetryCommand};
mod value_enums;
pub(crate) use value_enums::{ProviderAuthArg, TranscriptModeArg};

#[derive(Parser, Debug)]
#[command(name = "jcode")]
#[command(version = jcode_build_meta::version())]
#[command(about = "J-Code: A coding agent using Claude Max or ChatGPT Pro subscriptions")]
pub(crate) struct Args {
    #[arg(skip)]
    pub(crate) captured_account_pins:
        std::collections::BTreeMap<String, crate::provider::AccountPin>,
    /// Experimental voice conversation mode with local spoken replies
    #[arg(long, global = true)]
    pub(crate) jarvis: bool,

    /// Preserve /jarvis scope when the terminal re-execs to resume a session.
    #[arg(long, global = true, hide = true, requires = "jarvis")]
    pub(crate) jarvis_session_only: bool,

    /// Experimental continuous microphone capture with actionable-speech gating
    #[arg(long, global = true)]
    pub(crate) jarvis_always_on: bool,

    /// Opt in to passive local window metadata in Jarvis mode (no screenshots)
    #[arg(long, global = true)]
    pub(crate) jarvis_screen: bool,

    /// Initial provider to use (jcode, claude, claude-code (Claude via the local Claude Code CLI), openai, openai-api, openrouter, azure, opencode, opencode-go, zai, 302ai, baseten, conifer, cortecs, comtegra, deepseek, fpt, firmware, huggingface, moonshotai, nebius, scaleway, stackit, groq, mistral, perplexity, togetherai, deepinfra, xai, grok-build, nvidia-nim, lmstudio, ollama, chutes, cerebras, alibaba-coding-plan, openai-compatible, cursor, copilot, gemini, antigravity, google, or auto-detect). Interactive sessions can switch providers with /model.
    #[arg(short, long, default_value = "auto", global = true)]
    pub(crate) provider: ProviderChoice,

    /// Working directory for the local client process
    #[arg(short = 'C', long, global = true)]
    pub(crate) cwd: Option<String>,

    /// Working directory to send to a remote server when using --socket
    #[arg(long, global = true)]
    pub(crate) remote_working_dir: Option<String>,

    /// Run the UI locally and attach to the persistent Jcode server on this SSH host
    #[arg(long, global = true, conflicts_with = "socket", value_name = "HOST")]
    pub(crate) ssh: Option<String>,

    /// Remote Jcode executable name or literal path (requires --ssh)
    #[arg(long, global = true, requires = "ssh", value_name = "PATH")]
    pub(crate) ssh_binary: Option<String>,

    /// Remote daemon socket override, for isolated servers (requires --ssh)
    #[arg(long, global = true, requires = "ssh", value_name = "PATH")]
    pub(crate) ssh_server_socket: Option<String>,

    /// Skip the automatic update check
    #[arg(long, global = true)]
    pub(crate) no_update: bool,

    /// Auto-update when new version is available (default: true for release builds)
    #[arg(long, global = true, default_value = "true")]
    pub(crate) auto_update: bool,

    /// Log tool inputs/outputs and token usage to stderr
    #[arg(long, global = true)]
    pub(crate) trace: bool,

    /// Suppress non-error CLI/status output for scripting and wrappers
    #[arg(long, global = true)]
    pub(crate) quiet: bool,

    /// Resume a session by ID, or list sessions if no ID provided
    #[arg(long, global = true, num_args = 0..=1, default_missing_value = "")]
    pub(crate) resume: Option<String>,

    /// Named session instruction profile (Markdown/YAML frontmatter; model, tools and permissions unchanged)
    #[arg(
        long = "agent",
        global = true,
        value_name = "NAME",
        conflicts_with = "resume"
    )]
    pub(crate) agent_profile_name: Option<String>,

    /// Internal: launched as a freshly spawned window, so skip heavy local resume bootstrap.
    #[arg(long, global = true, hide = true)]
    pub(crate) fresh_spawn: bool,

    /// Internal: canonical global hotkey that launched this process.
    #[arg(long, global = true, hide = true, value_name = "CHORD")]
    pub(crate) spawn_hotkey: Option<String>,

    /// Disable auto-detection of jcode repository and self-dev mode
    #[arg(long, global = true)]
    pub(crate) no_selfdev: bool,

    /// Rehearse first-run onboarding on launch: the real flow, as if jcode
    /// were new on this machine (same as `/onboarding-sim`).
    #[arg(long = "onboarding-sim")]
    pub(crate) onboarding_sim: bool,

    /// Launch the normal TUI, skip onboarding, then autoplay a safe simulation
    /// of receiving, downloading, installing, and restarting after an update.
    #[arg(long = "update-sim")]
    pub(crate) update_sim: bool,

    /// Custom socket path for server/client communication.
    ///
    /// Clients dial this path instead of the shared daemon socket. A headless
    /// `run` hosts its agent in-process, so nothing binds the path until a
    /// tool needs a server (today: `swarm`); the first such tool starts a
    /// temporary server here that exits with the run, leaving no daemon
    /// behind on a one-off socket.
    #[arg(long, global = true)]
    pub(crate) socket: Option<String>,

    /// Connect to the shared multi-tenant serverless runtime over HTTPS using your Jcode account (no SSH key required)
    #[arg(long, global = true)]
    pub(crate) serverless: bool,

    /// Run plain interactive sessions against the local daemon instead of the
    /// serverless runtime (default; JCODE_SERVERLESS=1 opts in)
    #[arg(long, global = true, conflicts_with = "serverless")]
    pub(crate) no_serverless: bool,

    /// Override the serverless gateway URL (default: JCODE_SERVERLESS_URL or https://runtime.jcode.sh)
    #[arg(long, global = true)]
    pub(crate) serverless_url: Option<String>,

    /// Operator/dev mode: tunnel to a serverless runtime over SSH instead of HTTPS auth exchange
    #[arg(long, global = true)]
    pub(crate) serverless_host: Option<String>,

    /// Enable debug socket (broadcasts all TUI state changes)
    #[arg(long, global = true)]
    pub(crate) debug_socket: bool,

    /// Model to use (e.g., claude-opus-4-6, gpt-5.5)
    #[arg(short, long, global = true)]
    pub(crate) model: Option<String>,

    /// Start the new session on the model and route a saved session last used.
    /// Best effort: an unknown session or one with no model starts on the default.
    #[arg(
        long = "model-from-session",
        value_name = "ID",
        conflicts_with_all = ["resume", "model"]
    )]
    pub(crate) model_from_session: Option<String>,

    /// Use this saved account for this window/run only (repeatable, one per
    /// provider; `claude-fox`, `openai-otter`, or an account email). Other
    /// windows and the default account are unchanged.
    #[arg(long = "account", value_name = "LABEL")]
    pub(crate) account: Vec<String>,

    /// Named provider profile from [providers.<name>] in config.toml.
    /// Implies --provider openai-compatible for OpenAI-compatible profiles.
    #[arg(long, global = true)]
    pub(crate) provider_profile: Option<String>,

    /// Tool profile to expose to the model: full, minimal/lite, or none.
    #[arg(long, global = true)]
    pub(crate) tool_profile: Option<String>,

    /// Comma-separated explicit allow-list of tools to expose, e.g. bash,read,write,apply_patch. Use '*' or 'all' for the unrestricted full toolset.
    #[arg(long, global = true)]
    pub(crate) tools: Option<String>,

    /// Comma-separated list of tools to hide after applying the selected profile.
    #[arg(long, global = true)]
    pub(crate) disabled_tools: Option<String>,

    /// Hide all built-in tools unless --tools or [tools].enabled opts tools back in.
    #[arg(long, global = true)]
    pub(crate) disable_base_tools: bool,

    /// MCP tool exposure mode: auto, eager, deferred, or on-demand.
    #[arg(long, global = true, value_parser = ["auto", "eager", "deferred", "on-demand"])]
    pub(crate) mcp_tools: Option<String>,

    /// Token estimate at which --mcp-tools=auto switches to deferred exposure.
    #[arg(long, global = true, value_name = "TOKENS")]
    pub(crate) mcp_tools_token_threshold: Option<usize>,

    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

impl Args {
    pub(crate) fn validate_agent_profile_selection(&self) -> Result<(), String> {
        if self.agent_profile_name.is_some() && (self.resume.is_some() || self.command.is_some()) {
            return Err("--agent is only supported when creating a new interactive session; it cannot be combined with --resume or a subcommand".to_string());
        }
        Ok(())
    }
}

mod cloud_commands;
pub(crate) use cloud_commands::{CloudCommand, CloudMachineAction, CloudMoveTarget};

mod cloud_sessions;
pub(crate) use cloud_sessions::*;

#[path = "args/restart.rs"]
mod restart;
pub(crate) use restart::RestartCommand;
#[path = "args_management.rs"]
mod management;
pub(crate) use management::AmbientCommand;
pub(crate) use management::AuthCommand;
pub(crate) use management::MemoryCommand;
pub(crate) use management::ModelCommand;
pub(crate) use management::ProviderCommand;
pub(crate) use management::SessionCommand;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::parse_args;

#[cfg(test)]
#[path = "args/trust_tests.rs"]
mod trust_tests;
