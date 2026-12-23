// Purpose: Check update channels, restart save and build store arguments.
// Invariants: Update accepts only the preview and stable channels.
// Outbound module/file tree:
// src/cli/args/tests/builds_and_updates.rs
// ├── external: clap [test]
// ├── external: std [test]
// └── src/cli/args/tests.rs
use super::*;

fn parse_update_command(argv: &[&str]) -> Result<(Option<String>, bool, bool, bool), clap::Error> {
    match parse_args(argv)?.command {
        Some(Command::Update {
            channel,
            prerelease,
            stable,
            set_channel_only,
        }) => Ok((channel, prerelease, stable, set_channel_only)),
        other => panic!("expected Command::Update, got {other:?}"),
    }
}

#[test]
fn update_channel_cli_is_explicit_and_limited_to_preview_and_stable() {
    for channel in ["preview", "prerelease", "stable"] {
        assert_eq!(
            parse_update_command(&["jcode", "update", "--channel", channel]).unwrap(),
            (Some(channel.to_string()), false, false, false)
        );
    }
    for flag in ["--prerelease", "--preview"] {
        assert_eq!(
            parse_update_command(&["jcode", "update", flag]).unwrap(),
            (None, true, false, false)
        );
    }
    assert_eq!(
        parse_update_command(&["jcode", "update", "--stable"]).unwrap(),
        (None, false, true, false)
    );
    assert_eq!(
        parse_update_command(&["jcode", "update"]).unwrap(),
        (None, false, false, false)
    );
    assert_eq!(
        parse_update_command(&[
            "jcode",
            "update",
            "--channel",
            "preview",
            "--set-channel-only",
        ])
        .unwrap(),
        (Some("preview".to_string()), false, false, true)
    );
    assert!(parse_update_command(&["jcode", "update", "--prerelease", "--stable"]).is_err());
    assert!(
        parse_update_command(&["jcode", "update", "--prerelease", "--channel", "stable"]).is_err()
    );
    for channel in ["main", "nightly", "unknown"] {
        assert!(parse_update_command(&["jcode", "update", "--channel", channel]).is_err());
    }
}

#[test]
fn restart_save_subcommand_parses() {
    let args = parse_args(["jcode", "restart", "save"]).unwrap();
    match args.command {
        Some(Command::Restart {
            action: RestartCommand::Save {
                auto_restore: false,
            },
        }) => {}
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn restart_save_auto_restore_flag_parses() {
    let args = parse_args(["jcode", "restart", "save", "--auto-restore"]).unwrap();
    match args.command {
        Some(Command::Restart {
            action: RestartCommand::Save { auto_restore: true },
        }) => {}
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn prune_builds_parses_keep_and_dry_run() {
    let args = parse_args(["jcode", "prune-builds", "--keep", "5", "--dry-run"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::PruneBuilds {
            keep: Some(5),
            dry_run: true
        })
    ));
    let args = parse_args(["jcode", "prune-builds"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::PruneBuilds {
            keep: None,
            dry_run: false
        })
    ));
}

#[test]
fn publish_build_parses_paths_and_validates_channels() {
    let args = parse_args([
        "jcode",
        "publish-build",
        "--source",
        "/prepared payload",
        "--version",
        "v-test",
        "--launcher",
        "/bin path/jcode",
        "--channel",
        "current",
        "--termux-launcher",
    ])
    .unwrap();
    match args.command {
        Some(Command::PublishBuild(build_store::PublishBuildArgs {
            source,
            version,
            launcher,
            channel,
            termux_launcher,
        })) => {
            assert_eq!(source, std::path::PathBuf::from("/prepared payload"));
            assert_eq!(version, "v-test");
            assert_eq!(launcher, std::path::PathBuf::from("/bin path/jcode"));
            assert_eq!(channel, "current");
            assert!(termux_launcher);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    assert!(
        parse_args([
            "jcode",
            "publish-build",
            "--source",
            "/prepared",
            "--version",
            "v-test",
            "--launcher",
            "/bin/jcode",
            "--channel",
            "unknown",
        ])
        .is_err()
    );
    assert!(parse_args(["jcode", "publish-build"]).is_err());
}
