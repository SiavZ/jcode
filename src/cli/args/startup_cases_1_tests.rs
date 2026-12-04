//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[test]
fn agent_profile_rejects_subcommands_instead_of_being_ignored() {
    let args = Args::try_parse_from(["jcode", "--agent", "reviewer", "run", "hello"]).unwrap();
    assert!(args.validate_agent_profile_selection().is_err());
    let args = Args::try_parse_from(["jcode", "--agent", "reviewer"]).unwrap();
    assert!(args.validate_agent_profile_selection().is_ok());
}

#[test]
fn cloud_move_selection_defaults_to_swarm_and_independent_sessions_are_explicit() {
    let args = Args::try_parse_from(["jcode", "cloud", "move"]).unwrap();
    assert!(
        matches!(args.command, Some(Command::Cloud(CloudCommand::Move {
        include_sessions, session_only: false, ..
    })) if include_sessions.is_empty())
    );

    let args = Args::try_parse_from([
        "jcode",
        "cloud",
        "move",
        "--include-session",
        "first",
        "--include-session",
        "second",
        "--dry-run",
    ])
    .unwrap();
    assert!(
        matches!(args.command, Some(Command::Cloud(CloudCommand::Move {
        include_sessions, session_only: false, dry_run: true, ..
    })) if include_sessions == ["first", "second"])
    );

    let args = Args::try_parse_from(["jcode", "cloud", "move", "--session-only"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Cloud(CloudCommand::Move {
            session_only: true,
            ..
        }))
    ));
    assert!(
        Args::try_parse_from([
            "jcode",
            "cloud",
            "move",
            "--session-only",
            "--include-session",
            "other"
        ])
        .is_err()
    );
}

#[test]
fn cli_completion_requires_the_validated_claude_cli_method() {
    assert!(
        Args::try_parse_from([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--claude-code-completion",
            "/tmp/synthetic-receipt"
        ])
        .is_err()
    );
    assert!(
        Args::try_parse_from([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--claude-code",
            "--no-validate",
            "--claude-code-completion",
            "/tmp/synthetic-receipt"
        ])
        .is_err()
    );
    assert!(
        Args::try_parse_from([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--claude-code",
            "--claude-code-completion",
            "/tmp/synthetic-receipt"
        ])
        .is_ok()
    );
}
