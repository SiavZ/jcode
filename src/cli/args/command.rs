// Purpose: Define every top-level jcode subcommand with its flags, aliases and help text.
// Invariants: Each variant keeps its documented name and aliases. Large flag sets live in Args structs beside it.
// Outbound module/file tree:
// src/cli/args/command.rs
// ├── external: clap [runtime]
// ├── external: std [runtime]
// ├── src/cli/args/account.rs
// ├── src/cli/args/build_store.rs
// ├── src/cli/args/cloud_commands.rs
// ├── src/cli/args/command_options.rs
// ├── src/cli/args/google.rs
// ├── src/cli/args/mcp.rs
// ├── src/cli/args/plugin.rs
// ├── src/cli/args/restart.rs
// ├── src/cli/args/server.rs
// ├── src/cli/args/telemetry_mobile.rs
// ├── src/cli/args/trust.rs
// ├── src/cli/args/value_enums.rs
// ├── src/cli/args_management.rs
// ├── src/cli/login.rs
// └── src/cli/provider_init.rs
use clap::Subcommand;

use super::account::AccountCommand;
use super::cloud_commands::CloudCommand;
use super::command_options::{
    AuthTestArgs, CompanionArgs, ProviderDoctorArgs, ProviderTestCoverageArgs, ReplayArgs,
};
use super::google::GoogleLoginArgs;
use super::management::{
    AmbientCommand, AuthCommand, MemoryCommand, ModelCommand, ProviderCommand, SessionCommand,
};
use super::mcp::McpCommand;
use super::restart::RestartCommand;
use super::server::ServerCommand;
use super::telemetry_mobile::{MobileCommand, TelemetryCommand};
use super::trust::TrustCommand;
use super::value_enums::TranscriptModeArg;
use crate::cli::provider_init::ProviderChoice;

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Install and manage plugins and plugin marketplaces
    Plugin(super::plugin::PluginArgs),

    /// List configured MCP servers or manage remote-server OAuth credentials
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },

    /// Review and approve exact project configuration snapshots
    Trust {
        #[command(subcommand)]
        action: TrustCommand,
    },

    /// Start the agent server (background daemon)
    Serve {
        /// Internal: mark this server as temporary so it can self-clean when its owner exits.
        #[arg(long, hide = true)]
        temporary_server: bool,

        /// Internal: owning process pid for a temporary server.
        #[arg(long, hide = true)]
        owner_pid: Option<u32>,

        /// Internal: idle shutdown timeout in seconds for a temporary server.
        #[arg(long, hide = true)]
        temp_idle_timeout_secs: Option<u64>,

        /// Stable display name for this server in connected clients and session pickers.
        ///
        /// Useful for long-lived remote runtimes, e.g. `fabian`, `john`, or
        /// `mount-cloud-fabian`. Unsafe characters are normalized before use.
        #[arg(long)]
        server_name: Option<String>,
    },

    /// Run as an Agent Client Protocol (ACP) adapter backed by the Jcode daemon
    Acp,

    /// Manage the background server daemon (e.g. `jcode server stop`).
    Server {
        #[command(subcommand)]
        action: ServerCommand,
    },

    /// Connect to a running server
    Connect,

    /// Run a single message and exit
    Run {
        /// Use this saved account for this run (repeatable, one per provider).
        #[arg(long = "account", value_name = "LABEL")]
        account: Vec<String>,
        /// Set the reasoning effort for this run (overrides a resumed session)
        #[arg(long, visible_alias = "reasoning-effort", value_name = "LEVEL")]
        effort: Option<String>,

        /// Emit a machine-readable JSON result instead of streaming text
        #[arg(long, conflicts_with = "ndjson")]
        json: bool,

        /// Emit newline-delimited JSON events while the response streams
        #[arg(long, conflicts_with = "json")]
        ndjson: bool,

        /// Attach a local video for a video-capable model (repeatable, 16 MiB per file)
        #[arg(long, value_name = "PATH")]
        video: Vec<std::path::PathBuf>,

        /// The message to send
        message: String,
    },

    /// Login to a provider via OAuth, API key, or local credentials
    Login {
        /// Provider to log in to. Equivalent to --provider for this command, e.g. `jcode login google`.
        // Distinct clap id: the global `--provider` flag also has id "provider";
        // sharing the id makes clap drop the flag inside `login` (so
        // `jcode login --provider x` errors) and propagate the global default
        // into this positional.
        #[arg(value_enum, id = "login_provider", value_name = "PROVIDER")]
        provider: Option<ProviderChoice>,

        /// Account label for multi-account support (stored labels are auto-numbered)
        #[arg(long, short = 'a')]
        account: Option<String>,

        /// Make this login the default account for new windows.
        #[arg(long = "default", id = "make_default")]
        make_default: bool,
        /// GitHub hostname for Copilot login (for example example.ghe.com); github.com selects public GitHub.
        #[arg(long, visible_alias = "github-host", value_name = "HOSTNAME")]
        enterprise_url: Option<String>,

        /// Do not open a local browser. Show a login QR for another device (useful over SSH).
        #[arg(long, alias = "headless")]
        no_browser: bool,

        /// Sign in with the installed Claude Code CLI instead of Jcode's OAuth flow.
        /// This is the default for `--provider claude` when `claude` is installed.
        /// Jcode asks before reusing the CLI's credentials.
        #[arg(long, conflicts_with_all = ["no_browser", "make_default", "account", "oauth"])]
        claude_code: bool,
        #[arg(
            long,
            hide = true,
            requires = "claude_code",
            conflicts_with = "no_validate"
        )]
        claude_code_completion: Option<std::path::PathBuf>,

        /// Use Jcode's own OAuth browser flow for Claude even when the
        /// Claude Code CLI is installed.
        #[arg(long)]
        oauth: bool,

        /// Print a script-friendly auth URL and persist temporary login state for later completion.
        #[arg(long, conflicts_with_all = ["callback_url", "auth_code"])]
        print_auth_url: bool,

        /// Complete a previously printed auth flow using a full callback URL or query string.
        #[arg(long, conflicts_with = "auth_code")]
        callback_url: Option<String>,

        /// Complete a previously printed auth flow using a provider-issued authorization code.
        #[arg(long, conflicts_with = "callback_url")]
        auth_code: Option<String>,

        /// Emit machine-readable JSON for script-friendly login flows.
        #[arg(long)]
        json: bool,

        /// Resume a pending scriptable login flow that does not require callback/code input.
        #[arg(long, conflicts_with_all = ["print_auth_url", "callback_url", "auth_code"])]
        complete: bool,

        /// Isolate temporary login state using 1-64 ASCII letters, digits, underscores or hyphens.
        #[arg(long, value_parser = crate::cli::login::parse_login_flow_id)]
        flow_id: Option<String>,

        /// Cancel only this provider's pending flow. Does not remove saved credentials.
        #[arg(long, requires = "flow_id", conflicts_with_all = ["print_auth_url", "callback_url", "auth_code", "complete", "account", "enterprise_url", "api_base", "api_key", "api_key_env"])]
        cancel: bool,

        /// Save credentials without running the post-login live provider validation.
        /// Useful for offline setup, CI, or when entering credentials before network access is available.
        #[arg(long)]
        no_validate: bool,

        /// OpenAI only: sign in by entering a short code at auth.openai.com/codex/device
        /// instead of a localhost callback. Suited to remote and cloud machines.
        #[arg(long, conflicts_with_all = ["callback_url", "auth_code"])]
        device_code: bool,

        #[command(flatten)]
        google: GoogleLoginArgs,

        /// API base / endpoint URL (OpenAI-compatible profiles, Azure endpoint).
        #[arg(long)]
        api_base: Option<String>,

        /// API key for any API-key provider. Use `-` to read it from stdin.
        /// If omitted, jcode prompts securely when needed.
        #[arg(long)]
        api_key: Option<String>,

        /// Read the API key from this environment variable (keeps secrets out of argv).
        /// For openai-compatible, also records which variable to use at runtime.
        #[arg(long)]
        api_key_env: Option<String>,

        /// AWS region for Bedrock (default us-east-2).
        #[arg(long)]
        region: Option<String>,
    },

    /// Log in to and manage your Jcode account
    Account {
        #[command(subcommand)]
        action: AccountCommand,
    },

    /// Sync session transcripts to your Jcode account for the iOS app
    Mobile {
        #[command(subcommand)]
        action: MobileCommand,
    },

    /// Run in simple REPL mode (no TUI)
    Repl,

    /// Update jcode to the latest version
    Update {
        /// Persist an update channel (stable permits returning from prerelease/preview).
        #[arg(long, value_parser = ["preview", "prerelease", "stable"])]
        channel: Option<String>,

        /// Switch to prerelease builds, install the latest prerelease, and live-reload running sessions.
        #[arg(long, alias = "preview", conflicts_with_all = ["channel", "stable"])]
        prerelease: bool,

        /// Switch back to stable releases, install the latest stable release, and live-reload running sessions.
        #[arg(long, conflicts_with_all = ["channel", "prerelease"])]
        stable: bool,

        /// Only persist the selected update channel without checking, downloading, or reloading.
        #[arg(long, hide = true)]
        set_channel_only: bool,
    },

    /// Show build/version information in human or JSON form
    Version {
        /// Emit JSON instead of plain text
        #[arg(long)]
        json: bool,
    },
    /// Delete old installed builds, keeping recent, referenced and running ones
    PruneBuilds {
        /// Unreferenced builds to keep, newest first (default: JCODE_KEEP_BUILDS or 3)
        #[arg(long)]
        keep: Option<usize>,
        /// Show what would be removed without deleting anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Publish a prepared build without exposing a partially installed version
    #[command(hide = true)]
    PublishBuild(super::build_store::PublishBuildArgs),
    /// Show usage limits for connected providers
    Usage {
        /// Emit JSON instead of plain text
        #[arg(long)]
        json: bool,
    },

    /// Inspect or change usage telemetry settings
    #[command(subcommand)]
    Telemetry(TelemetryCommand),

    /// Self-development mode: run as a canary session on the shared server
    #[command(alias = "selfdev")]
    SelfDev {
        /// Build and test a new canary version before launching
        #[arg(long)]
        build: bool,
    },

    /// Debug socket CLI - interact with running jcode server
    Debug {
        /// Debug command to run (list, start, sessions, create_session, message, tool, state, history, etc.)
        #[arg(default_value = "help")]
        command: String,

        /// Optional argument for the command
        #[arg(default_value = "")]
        arg: String,

        /// Target a specific session by ID
        #[arg(short = 'S', long)]
        session: Option<String>,

        /// Connect to specific server socket path
        #[arg(short = 's', long)]
        socket: Option<String>,

        /// Wait for response to complete (for message command)
        #[arg(short, long)]
        wait: bool,
    },

    /// Authentication status and validation helpers
    #[command(subcommand)]
    Auth(AuthCommand),

    /// Provider discovery and selection helpers
    #[command(subcommand)]
    Provider(ProviderCommand),

    /// Memory management commands
    #[command(subcommand)]
    Memory(MemoryCommand),

    /// Session management commands
    #[command(subcommand)]
    Session(SessionCommand),

    /// Ambient mode management
    #[command(subcommand)]
    Ambient(AmbientCommand),

    /// Optional Jcode Cloud/Jade integration commands
    #[command(subcommand)]
    Cloud(CloudCommand),

    /// Generate a pairing code for iOS/web client
    Pair {
        /// List paired devices instead of generating a code
        #[arg(long)]
        list: bool,

        /// Revoke a paired device by name or ID
        #[arg(long)]
        revoke: Option<String>,
    },

    /// Review and respond to pending ambient permission requests
    Permissions,

    /// Inject externally transcribed text into the active Jcode TUI
    Transcript {
        /// Transcript text. If omitted, reads from stdin.
        text: Option<String>,

        /// How to apply the transcript inside Jcode
        #[arg(long, value_enum, default_value = "send")]
        mode: TranscriptModeArg,

        /// Target a specific live session instead of the active TUI
        #[arg(short = 'S', long)]
        session: Option<String>,
    },

    /// Run the desktop companion: opens URLs and terminals, global voice and
    /// the lid override for the shared server, in this login session
    Companion(CompanionArgs),

    /// Run configured dictation: send to last-focused jcode client or type raw text
    Dictate {
        /// Type the transcript into the focused app instead of sending to jcode
        #[arg(long)]
        r#type: bool,
    },

    /// Set up the platform global hotkey to launch jcode
    SetupHotkey {
        /// Internal: run as the macOS hotkey listener process.
        #[arg(long, hide = true)]
        listen_macos_hotkey: bool,

        /// Internal: show a rate-limited shortcut reminder from a CLI SessionStart hook.
        #[arg(long, hide = true, value_name = "CLI")]
        notify_cli_launch: Option<String>,

        /// Internal: run as the Windows hotkey listener process.
        #[arg(long, hide = true)]
        listen_windows_hotkey: bool,

        /// Remove the installed platform global hotkey listener.
        #[arg(long)]
        uninstall: bool,
    },

    /// Install platform launcher integration (Windows shortcut; macOS notification helper)
    SetupLauncher,

    /// Browser automation setup and status
    Browser {
        /// Action (setup, status, detect, chatgpt-login, chatgpt-status)
        #[arg(default_value = "setup")]
        action: String,

        /// Browser to target: auto (default: detect your browser), firefox,
        /// chrome, chromium, edge, brave, opera, or safari
        browser: Option<String>,
    },

    /// Replay a saved session in the TUI
    Replay(ReplayArgs),

    /// Model management commands
    #[command(subcommand)]
    Model(ModelCommand),

    /// Show live verification coverage. With no provider/model, prints the full coverage summary.
    #[command(name = "provider-test-coverage", alias = "model-status")]
    ProviderTestCoverage(ProviderTestCoverageArgs),

    /// Diagnose why a provider/model or the model picker is broken by walking the
    /// strict end-to-end checkpoints (catalog, picker, model-switch, chat, streaming, tools).
    #[command(name = "provider-doctor", alias = "provider-strict-e2e")]
    ProviderDoctor(ProviderDoctorArgs),

    /// Test authentication end-to-end: login (optional), credential probe, refresh, and provider smoke
    AuthTest(AuthTestArgs),

    /// Save or restore the current set of open jcode windows across a system reboot
    Restart {
        #[command(subcommand)]
        action: RestartCommand,
    },

    /// Show a live macOS menu bar indicator with running/streaming session counts
    #[command(alias = "menu-bar", alias = "statusbar")]
    Menubar {
        /// Start the configured helper if missing, then exit (bundled Desktop).
        #[arg(long, hide = true, conflicts_with_all = ["once", "json"])]
        ensure: bool,

        /// Print the current counts once as text and exit (no menu bar item)
        #[arg(long)]
        once: bool,

        /// Emit the current counts as JSON and exit
        #[arg(long, conflicts_with = "once")]
        json: bool,
    },

    /// Serve the stable harness API on a Unix socket, for SDK clients.
    ///
    /// This is the endpoint the TypeScript SDK (`@1jehuang/jcode-sdk`) connects to. It
    /// ships in the released binary on purpose: the API is only "generally
    /// available" if reaching it does not require a Rust toolchain and a
    /// source checkout.
    #[cfg(unix)]
    #[command(name = "api-bridge", alias = "api")]
    ApiBridge {
        /// Path of the API socket to listen on (default: $XDG_RUNTIME_DIR/jcode-api.sock)
        ///
        /// Named `--api-socket` rather than `--socket` because the global
        /// `--socket` already selects the *internal daemon* socket, and clap
        /// binds the global first: a subcommand `--socket` silently pointed
        /// both ends of the bridge at the same path.
        #[arg(long = "api-socket")]
        api_socket: Option<String>,

        /// Serve one API connection on stdin/stdout (for SSH SDK clients).
        /// Starts the shared daemon if needed; does not create an API socket.
        #[arg(long, conflicts_with = "api_socket")]
        stdio: bool,

        /// On stdin EOF cancel and archive the current session if this bridge created it.
        #[arg(long, requires = "stdio")]
        cleanup_on_eof: bool,

        /// Require a serverless relay with native history and explicit Stop support.
        /// Older companions reject this flag before opening an unsafe relay.
        #[arg(long)]
        require_serverless_context: bool,
    },
}
