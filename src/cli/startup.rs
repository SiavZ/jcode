// Purpose: Prepare logging, environment, configuration and hooks, then run the parsed command.
// Invariants: Arguments are parsed before any startup side effect.
// Outbound module/file tree:
// src/cli/startup.rs
// ├── crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-app-core/src/startup_profile.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory_log.rs
// ├── crates/jcode-base/src/output_style.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_list_cache.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── external: anyhow [runtime]
// ├── external: clap [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/args.rs
// ├── src/cli/dispatch.rs
// ├── src/cli/login.rs
// ├── src/cli/output.rs
// ├── src/cli/proctitle.rs
// ├── src/cli/provider_init.rs
// ├── src/cli/startup/provider_runtimes.rs
// ├── src/cli/startup/tests.rs
// ├── src/cli/startup/update_check.rs
// ├── src/cli/startup_accounts.rs
// ├── src/cli/terminal.rs
// └── src/lib.rs
use anyhow::Result;
use clap::Parser;

use crate::{logging, perf, server, setup_hints, startup_profile, storage, telemetry};

use super::{
    args::{Args, Command},
    dispatch, output, terminal,
};

mod provider_runtimes;
mod update_check;

pub use provider_runtimes::register_external_provider_runtimes;
use update_check::spawn_background_update_check;

fn sync_output_style_from_config() {
    crate::output_style::set_emoji_enabled(crate::config::config().display.emoji);
}

/// Whether `argv` starts the agent server.
fn is_serve_invocation(argv: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    Args::try_parse_from(argv).is_ok_and(|args| matches!(args.command, Some(Command::Serve { .. })))
}

/// Drop the agent identity of the pane this server was started from. The
/// server is shared by every pane's client and a client respawns it within
/// a second of its exit, so without this every session's tools spoke as that
/// one pane's agent (1.12.2026: the docs lane acted as booking after a clear).
///
/// # Safety
///
/// Call before any other thread exists: it changes the process environment.
pub unsafe fn drop_pane_identity_if_serving() {
    if is_serve_invocation(std::env::args_os()) {
        for key in crate::terminal_launch::AGENT_IDENTITY_ENV_VARS {
            // SAFETY: the caller guarantees no other thread can read the env.
            jcode_env::remove_var(key);
        }
    }
}

fn runtime_worker_threads(args: &Args) -> Option<usize> {
    let Some(Command::Serve {
        temporary_server, ..
    }) = &args.command
    else {
        return None;
    };
    // Each private launch has its own daemon. Bound only its async pool, not
    // blocking work, and leave explicit sizing (including validation) to Tokio.
    if args.ssh.is_some()
        || !(*temporary_server || server::temporary_server_enabled())
        || jcode_env::var_os("TOKIO_WORKER_THREADS").is_some()
    {
        return None;
    }
    Some(
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4),
    )
}

/// Parse once before creating workers. Global options may precede `serve`,
/// and clients can inherit a daemon's environment without being servers.
pub fn run_with_runtime() -> Result<()> {
    let args = Args::parse();
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    // A selfdev daemon can exhaust the default worker stack starting a Claude Code turn.
    if matches!(args.command, Some(Command::Serve { .. }))
        && jcode_env::var_os("RUST_MIN_STACK").is_none()
    {
        builder.thread_stack_size(8 * 1024 * 1024);
    }
    if let Some(workers) = runtime_worker_threads(&args) {
        builder.worker_threads(workers);
    }
    builder.enable_all().build()?.block_on(run_with_args(args))
}

/// Entry point for callers that already own a Tokio runtime.
pub async fn run() -> Result<()> {
    run_with_args(Args::parse()).await
}

async fn run_with_args(mut args: Args) -> Result<()> {
    // Parsing happened before startup side effects. Invalid arguments and --help
    // must not harden credential files or create configuration/telemetry state.
    args.captured_account_pins = super::startup_accounts::prepare(&mut args)?;
    // Data belongs to the executable, not to the application/TUI dependency
    // chain. Every entrypoint using this startup path gets version-matched docs.
    crate::register_bundled_docs();
    // Interactive login prompts (masked secrets, QR codes) are a terminal
    // concern. The shared auth flows reach them through this presenter.
    super::login::install_terminal_login_presenter();
    // Snapshot user-supplied provider env before provider init rewrites it.
    super::provider_init::capture_user_openrouter_model_env();
    // Credential import, installer publication, and explicit MCP management
    // must run without normal agent startup hardening, migrations, telemetry,
    // or provider discovery.
    if args.ssh.is_none()
        && matches!(
            args.command,
            Some(
                Command::Auth(super::args::AuthCommand::Import { .. })
                    | Command::PublishBuild(_)
                    | Command::Mcp { .. }
                    | Command::Trust { .. }
                    | Command::Plugin(_)
            )
        )
    {
        if let Some(cwd) = &args.cwd
            && !matches!(args.command, Some(Command::Plugin(_)))
        {
            std::env::set_current_dir(cwd)?;
        }
        return dispatch::run_main(args).await;
    }
    startup_profile::init();

    terminal::install_panic_hook();
    startup_profile::mark("panic_hook");

    logging::init();
    startup_profile::mark("logging_init");
    // Old log pruning now runs on a background thread inside logging::init(),
    // so it no longer blocks startup. Memory-event logs have a separate,
    // longer (14-day) retention, so prune them on their own background thread.
    std::thread::Builder::new()
        .name("jcode-memlog-cleanup".to_string())
        .spawn(crate::memory_log::cleanup_old_memory_logs)
        .ok();
    // Prune stale per-session `.bak` recovery copies (never the transcripts
    // themselves) so the sessions directory does not grow without bound.
    std::thread::Builder::new()
        .name("jcode-session-bak-prune".to_string())
        .spawn(crate::session::prune_old_session_backups)
        .ok();
    // Record which binary actually launched. Stale copies earlier on PATH (or a
    // shortcut pinned to an old install) otherwise look identical to the
    // updated launcher in logs, and keep re-offering the same update (#1626).
    logging::info(&format!(
        "jcode starting (version={}, exe={})",
        jcode_build_meta::version(),
        std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "unknown".to_string())
    ));

    // Wire config-reload reactions without making config depend on auth/bus:
    // when the config cache reloads, invalidate the auth-status cache and
    // broadcast a models-updated event.
    sync_output_style_from_config();
    crate::config::on_config_reloaded(sync_output_style_from_config);
    crate::config::on_config_reloaded(crate::auth::AuthStatus::invalidate_cache);
    crate::config::on_config_reloaded(|| crate::bus::Bus::global().publish_models_updated());

    // Invert the legacy provider_catalog -> auth dependency: provider_catalog
    // consults registered fallback resolvers, and auth (the higher layer)
    // registers its external-CLI credential scan here.
    crate::provider_catalog::register_api_key_fallback_resolver(
        crate::auth::external::load_api_key_for_env,
    );

    // Register externally-implemented provider runtimes with the base
    // provider registry. These crates sit downstream of jcode-base (so
    // provider edits do not rebuild the app spine), which means base cannot
    // name their concrete types; this composition root wires them up instead.
    register_external_provider_runtimes();

    // Invert the legacy safety -> notifications dependency: safety raises a
    // permission request and the notifications layer (which depends on safety
    // types) delivers it via the dispatcher registered here.
    crate::safety::register_permission_notifier(|action, description, request_id| {
        crate::notifications::NotificationDispatcher::new().dispatch_permission_request(
            action,
            description,
            request_id,
        );
    });

    // Invert the legacy memory -> skill dependency: memory collects synthetic
    // entries from registered providers, and skill (the higher layer that
    // depends on MemoryEntry) registers its registry->memory adapter here.
    // The shared snapshot holds global skills only; memory retrieval is
    // process-scoped, so compose the project overlay from the process cwd
    // (issue #457 keeps session overlays out of the shared registry).
    crate::memory::register_synthetic_entry_provider(|| {
        let global = crate::skill::SkillRegistry::shared_snapshot();
        crate::skill::SkillRegistry::effective_for_working_dir(&global, None)
            .list()
            .into_iter()
            .map(|skill| skill.as_memory_entry())
            .collect()
    });

    // Invert the legacy server -> tui dependency: the TUI session picker owns
    // the session-list cache and registers its invalidator here, so the server
    // can drop the cache (e.g. after a rename) without referencing tui.
    crate::session_list_cache::register_invalidator(
        crate::tui::session_picker::invalidate_session_list_cache,
    );

    // Invert the legacy tui -> cli dependency for shared-server spawning: the
    // CLI owns the provider-bootstrap spawn logic and registers it here, so the
    // TUI reconnect loop can request a replacement server via server_spawn
    // without referencing cli.
    crate::server_spawn::register_default_server_spawner(Box::new(|| {
        Box::pin(async {
            dispatch::spawn_server(&crate::cli::provider_init::ProviderChoice::Auto, None, None)
                .await
        })
    }));

    crate::tui::keybind::log_keybinding_default_warnings();
    crate::platform::raise_nofile_limit_best_effort(8_192);
    startup_profile::mark("nofile_limit");

    storage::harden_user_config_permissions();
    startup_profile::mark("perm_harden");

    perf::init_background();
    startup_profile::mark("perf_init");

    // Telemetry settings commands must run before they can cause telemetry. In
    // particular, a first-ever `jcode telemetry disable` must not emit the
    // install event that the command is trying to opt out of. Keep the normal
    // startup ordering unchanged for every other invocation.
    if !is_telemetry_subcommand_invocation(std::env::args_os()) {
        telemetry::record_install_if_first_run();
        telemetry::record_upgrade_if_needed();
    }
    startup_profile::mark("telemetry_check");

    let args = parse_and_prepare_args(args)?;
    spawn_background_update_check(&args);

    if let Err(e) = dispatch::run_main(args).await {
        report_main_error(&e);
        return Err(e);
    }

    Ok(())
}

fn is_telemetry_subcommand_invocation(
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> bool {
    let mut args = args.into_iter().skip(1);
    while let Some(arg) = args.next() {
        let arg = arg.as_ref();
        if arg == std::ffi::OsStr::new("telemetry") {
            return true;
        }
        let text = arg.to_string_lossy();
        if !text.starts_with('-') {
            return false;
        }
        if text == "--" {
            return args
                .next()
                .is_some_and(|arg| arg.as_ref() == std::ffi::OsStr::new("telemetry"));
        }
        let option = text.split_once('=').map_or(text.as_ref(), |(name, _)| name);
        let takes_separate_value = !text.contains('=')
            && matches!(
                option,
                "-p" | "--provider"
                    | "-C"
                    | "--cwd"
                    | "--remote-working-dir"
                    | "--ssh"
                    | "--ssh-binary"
                    | "--ssh-server-socket"
                    | "--spawn-hotkey"
                    | "--socket"
                    | "-m"
                    | "--model"
                    | "--provider-profile"
                    | "--tool-profile"
                    | "--mcp-tools"
                    | "--mcp-tools-token-threshold"
                    | "--tools"
                    | "--disabled-tools"
            );
        if takes_separate_value && args.next().is_none() {
            return false;
        }
    }
    false
}

fn parse_and_prepare_args(args: Args) -> Result<Args> {
    startup_profile::mark("args_parse");

    if let Some(chord) = args.spawn_hotkey.as_deref() {
        setup_hints::record_launch_hotkey_use(chord);
    }

    output::set_quiet_enabled(args.quiet);
    if args.jarvis || args.jarvis_always_on || args.jarvis_screen {
        anyhow::ensure!(
            matches!(args.command, None | Some(Command::SelfDev { build: false })),
            "--jarvis currently supports the interactive TUI only"
        );
        // Validate the selected backend before entering raw terminal mode.
        drop(crate::tui::jarvis::create_speech_player()?);
        if args.jarvis_session_only {
            crate::tui::jarvis::enable_for_session();
        } else {
            crate::tui::jarvis::enable();
        }
        if args.jarvis_always_on {
            crate::tui::jarvis::enable_always_on();
        }
        if args.jarvis_screen {
            crate::tui::jarvis::enable_screen();
        }
    }

    if let Some(cwd) = &args.cwd {
        std::env::set_current_dir(cwd)?;
        logging::info(&format!("Changed working directory to: {}", cwd));
    }

    validate_remote_working_dir(args.remote_working_dir.as_deref())?;

    if args.trace {
        crate::env::set_var("JCODE_TRACE", "1");
    }

    if let Some(ref socket) = args.socket {
        server::set_socket_path(socket);
    }

    crate::cli::proctitle::set_initial_title(&args);

    Ok(args)
}

fn validate_remote_working_dir(remote_working_dir: Option<&str>) -> Result<()> {
    if let Some(remote_working_dir) = remote_working_dir
        && !remote_working_dir_is_absolute(remote_working_dir)
    {
        anyhow::bail!("--remote-working-dir must be an absolute path");
    }
    Ok(())
}

fn remote_working_dir_is_absolute(path: &str) -> bool {
    if path.starts_with('/') || path.starts_with('\\') {
        return true;
    }

    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
        && bytes[0].is_ascii_alphabetic()
}

fn report_main_error(error: &anyhow::Error) {
    let error_str = format!("{:?}", error);
    logging::error(&error_str);

    if let Some(session_id) = terminal::get_current_session() {
        output::stderr_blank_line();
        output::stderr_info("\x1b[33mTo restore this session, run:\x1b[0m");
        output::stderr_info(format!("  jcode --resume {}", session_id));
        output::stderr_blank_line();
    }
}

#[cfg(test)]
mod tests;
