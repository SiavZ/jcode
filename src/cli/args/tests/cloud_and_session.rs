// Purpose: Check the session rename and cloud session subcommands.
// Invariants: Local auth is preserved on cloud return only when asked for.
// Outbound module/file tree:
// src/cli/args/tests/cloud_and_session.rs
// └── src/cli/args/tests.rs
use super::*;

#[test]
fn session_rename_subcommand_parses() {
    let args = parse_args([
        "jcode",
        "session",
        "rename",
        "fox",
        "release planning",
        "--json",
    ])
    .unwrap();
    match args.command {
        Some(Command::Session(SessionCommand::Rename {
            session,
            name,
            clear,
            json,
        })) => {
            assert_eq!(session, "fox");
            assert_eq!(name.as_deref(), Some("release planning"));
            assert!(!clear);
            assert!(json);
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args(["jcode", "session", "rename", "fox", "--clear"]).unwrap();
    match args.command {
        Some(Command::Session(SessionCommand::Rename {
            session,
            name,
            clear,
            json,
        })) => {
            assert_eq!(session, "fox");
            assert!(name.is_none());
            assert!(clear);
            assert!(!json);
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn cloud_sessions_subcommands_parse() {
    let args = parse_args([
        "jcode",
        "cloud",
        "sessions",
        "configure",
        "--api-base",
        "https://jade.example",
        "--api-token-env",
        "JADE_TOKEN",
        "--api-token-id",
        "dev-admin",
        "--user-id",
        "jeremy",
        "--helper",
        "/tmp/jade_sessions.py",
    ])
    .unwrap();

    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action:
                CloudSessionsCommand::Configure {
                    api_base,
                    api_token_env,
                    api_token_id,
                    user_id,
                    helper,
                    clear,
                    ..
                },
        })) => {
            assert_eq!(api_base.as_deref(), Some("https://jade.example"));
            assert_eq!(api_token_env.as_deref(), Some("JADE_TOKEN"));
            assert_eq!(api_token_id.as_deref(), Some("dev-admin"));
            assert_eq!(user_id.as_deref(), Some("jeremy"));
            assert_eq!(helper.as_deref(), Some("/tmp/jade_sessions.py"));
            assert!(!clear);
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args(["jcode", "cloud", "sessions", "status", "--json"]).unwrap();
    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action: CloudSessionsCommand::Status { json },
        })) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args([
        "jcode",
        "cloud",
        "sessions",
        "upload-latest",
        "--sessions-dir",
        "/tmp/sessions",
        "--user-id",
        "jeremy",
        "--profile",
        "test-profile",
        "--region",
        "us-east-1",
    ])
    .unwrap();

    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action:
                CloudSessionsCommand::UploadLatest {
                    sessions_dir,
                    raw,
                    jade,
                },
        })) => {
            assert_eq!(sessions_dir, "/tmp/sessions");
            assert!(!raw);
            assert_eq!(jade.user_id, "jeremy");
            assert_eq!(jade.profile.as_deref(), Some("test-profile"));
            assert_eq!(jade.region.as_deref(), Some("us-east-1"));
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args([
        "jcode",
        "cloud",
        "sessions",
        "view",
        "session_123",
        "--format",
        "html",
        "--open",
    ])
    .unwrap();

    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action:
                CloudSessionsCommand::View {
                    session_id,
                    format,
                    open,
                    ..
                },
        })) => {
            assert_eq!(session_id, "session_123");
            assert!(matches!(format, CloudSessionViewFormat::Html));
            assert!(open);
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args([
        "jcode",
        "cloud",
        "sessions",
        "sync",
        "--all",
        "--max",
        "5",
        "--dry-run",
        "--json",
        "--user-id",
        "jeremy",
    ])
    .unwrap();

    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action:
                CloudSessionsCommand::Sync {
                    sessions_dir,
                    since_days,
                    all,
                    max,
                    min_interval_mins,
                    raw,
                    dry_run,
                    force,
                    json,
                    jade,
                },
        })) => {
            assert!(sessions_dir.is_none());
            assert!(since_days.is_none());
            assert!(all);
            assert_eq!(max, 5);
            assert!(min_interval_mins.is_none());
            assert!(!raw);
            assert!(dry_run);
            assert!(!force);
            assert!(json);
            assert_eq!(jade.user_id, "jeremy");
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn cloud_return_preserves_local_auth_only_when_explicit() {
    for explicit in [false, true] {
        let mut argv = vec![
            "jcode",
            "cloud",
            "return",
            "--session",
            "old-cloud-session",
            "--refs-only",
        ];
        if explicit {
            argv.push("--keep-local-auth");
        }
        let args = parse_args(argv).unwrap();
        match args.command {
            Some(Command::Cloud(CloudCommand::Return {
                session,
                refs_only,
                keep_local_auth,
                ..
            })) => {
                assert_eq!(session.as_deref(), Some("old-cloud-session"));
                assert!(refs_only);
                assert_eq!(keep_local_auth, explicit);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
}
