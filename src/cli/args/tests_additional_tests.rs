use super::*;

#[test]
fn cli_command_tree_is_consistent() {
    use clap::CommandFactory;
    on_large_stack(|| Args::command().debug_assert());
}

#[test]
fn cloud_credentials_requires_the_global_provider() {
    let command = ["jcode", "cloud", "credentials", "--account", "fixture"];
    assert!(parse_args(command).is_err());
    for name in ["claude", "openai"] {
        let args = parse_args(command.into_iter().chain(["--provider", name])).unwrap();
        assert!(matches!(
            args.command,
            Some(Command::Cloud(CloudCommand::Credentials { provider, account, .. }))
                if provider.as_arg_value() == name && account == "fixture"
        ));
    }
}

#[test]
fn cloud_lifecycle_commands_parse_their_contracts() {
    for command in ["send", "status", "wait", "logs", "inspect", "run-detached"] {
        let mut argv = vec!["jcode", "cloud", command, "--session", "session_test"];
        if matches!(command, "send" | "run-detached") {
            argv.push("continue the task");
        }
        assert!(parse_args(argv).is_ok(), "{command}");
        assert!(
            parse_args(["jcode", "cloud", command]).is_err(),
            "{command} requires a session"
        );
    }
    let args = parse_args([
        "jcode",
        "cloud",
        "wait",
        "--session",
        "s",
        "--timeout",
        "0",
        "--messages",
        "3",
        "--json",
    ])
    .unwrap();
    assert!(
        matches!(args.command, Some(Command::Cloud(CloudCommand::Wait { session, timeout: 0, messages: 3, json: true })) if session == "s")
    );
    let args = parse_args([
        "jcode",
        "cloud",
        "fork",
        "--session",
        "parent",
        "--prompt",
        "child task",
        "--host",
        "my-box",
        "--json",
    ])
    .unwrap();
    assert!(
        matches!(args.command, Some(Command::Cloud(CloudCommand::Fork { session: Some(parent), prompt: Some(prompt), target, json: true })) if parent == "parent" && prompt == "child task" && target.host.as_deref() == Some("my-box"))
    );
    assert!(parse_args(["jcode", "cloud", "fork"]).is_ok());
    assert!(parse_args(["jcode", "cloud", "doctor", "--json"]).is_ok());
    let args = parse_args(["jcode", "cloud", "problems", "--limit", "0", "--json"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Cloud(CloudCommand::Problems {
            limit: 0,
            json: true
        }))
    ));
}
