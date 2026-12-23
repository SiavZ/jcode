// Purpose: Check the serverless context guard and API startup without local fallback.
// Invariants: No test contacts a gateway.
// Outbound module/file tree:
// src/cli/dispatch/tests/serverless_startup.rs
// ├── external: anyhow [test]
// ├── external: clap [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── src/cli/dispatch_tests.rs
use super::*;

#[test]
fn no_serverless_overrides_serverless_default() {
    // Default on, no flags: opt in.
    assert!(should_default_to_serverless(
        false,
        false,
        false,
        false,
        || true
    ));
    // Default on but --no-serverless: stay local, and never consult the default.
    assert!(!should_default_to_serverless(
        false,
        true,
        false,
        false,
        || { panic!("default must not be consulted when --no-serverless is set") }
    ));
    // Default off: stay local.
    assert!(!should_default_to_serverless(
        false,
        false,
        false,
        false,
        || false
    ));
    // Subcommands and explicit sockets are never redirected.
    assert!(!should_default_to_serverless(
        false,
        false,
        true,
        false,
        || true
    ));
    assert!(!should_default_to_serverless(
        false,
        false,
        false,
        true,
        || true
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn serverless_api_startup_waits_for_owned_daemon() {
    let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let completed = ready.clone();
    await_serverless_startup(async move {
        tokio::task::yield_now().await;
        completed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    })
    .await
    .unwrap();
    assert!(ready.load(std::sync::atomic::Ordering::SeqCst));
}

#[cfg(unix)]
#[tokio::test]
async fn serverless_api_startup_propagates_exchange_and_spawn_errors() {
    for message in ["grant exchange failed", "owned daemon startup failed"] {
        let error = await_serverless_startup(async { anyhow::bail!(message) })
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), message);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn serverless_api_requires_existing_daemon_instead_of_local_fallback() {
    for ready in [true, false] {
        let result = prepare_api_daemon(true, async { ready }, async {
            panic!("serverless API must never start a local provider")
        })
        .await;
        assert_eq!(result.is_ok(), ready);
        if let Err(error) = result {
            assert!(
                error
                    .to_string()
                    .contains("refusing to start a local daemon")
            );
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn local_api_still_starts_its_daemon() {
    let error = prepare_api_daemon(
        false,
        async { panic!("local startup uses the normal daemon spawner") },
        async { anyhow::bail!("local spawn called") },
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "local spawn called");
}

#[cfg(unix)]
#[inline(never)]
fn parse_serverless_mobile_guard(argv: &[&str]) -> Result<(bool, bool, bool), clap::Error> {
    let argv: Vec<String> = argv.iter().map(|value| value.to_string()).collect();
    std::thread::Builder::new()
        .name("parse-mobile-guard-cli".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let args = <Args as clap::Parser>::try_parse_from(argv)?;
            match args.command {
                Some(Command::ApiBridge {
                    stdio,
                    require_serverless_context,
                    ..
                }) => Ok((args.serverless, stdio, require_serverless_context)),
                other => panic!("expected API bridge, got {other:?}"),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn serverless_mobile_guard_accepts_exact_production_launcher() {
    for command in ["api", "api-bridge"] {
        let parsed = parse_serverless_mobile_guard(&[
            "jcode",
            "--no-update",
            "--serverless",
            command,
            "--stdio",
            "--require-serverless-context",
        ])
        .unwrap();
        assert_eq!(parsed, (true, true, true));
        validate_serverless_context_guard(parsed.2, parsed.0).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn serverless_mobile_guard_rejects_local_api_launch() {
    let (serverless, _, required) =
        parse_serverless_mobile_guard(&["jcode", "api", "--stdio", "--require-serverless-context"])
            .unwrap();
    let error = validate_serverless_context_guard(required, serverless).unwrap_err();
    assert!(error.to_string().contains("--serverless"));
    assert!(validate_serverless_context_guard(false, false).is_ok());
}

#[cfg(unix)]
#[test]
fn serverless_mobile_guard_is_discoverable_without_starting_runtime() {
    let help =
        parse_serverless_mobile_guard(&["jcode", "--no-update", "--serverless", "api", "--help"])
            .unwrap_err();
    assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
    assert!(help.to_string().contains("--require-serverless-context"));
}
