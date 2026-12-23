// Purpose: Check provider-specific login flags for Claude, Copilot and credential import.
// Invariants: Conflicting browser and Claude Code flags fail to parse.
// Outbound module/file tree:
// src/cli/args/tests/login_providers.rs
// └── src/cli/args/tests.rs
use super::*;

#[test]
fn claude_code_login_flag_parses_and_conflicts_with_no_browser() {
    let args = parse_args(["jcode", "login", "--provider", "claude", "--claude-code"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Login {
            claude_code: true,
            ..
        })
    ));

    for browser_flag in ["--no-browser", "--headless"] {
        assert!(
            parse_args([
                "jcode",
                "login",
                "--provider",
                "claude",
                "--claude-code",
                browser_flag,
            ])
            .is_err()
        );
    }
    assert!(
        parse_args([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--claude-code",
            "--default",
        ])
        .is_err()
    );
    assert!(
        parse_args([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--claude-code",
            "--account",
            "work",
        ])
        .is_err()
    );
}

#[test]
fn should_parse_native_enterprise_copilot_login() {
    let args = parse_args([
        "jcode",
        "login",
        "--provider",
        "copilot",
        "--enterprise-url",
        "example.ghe.com",
        "--no-browser",
    ])
    .unwrap();
    assert!(
        matches!(args.command, Some(Command::Login { enterprise_url: Some(host), no_browser: true, .. }) if host == "example.ghe.com")
    );
}

#[test]
fn should_parse_github_host_alias_for_native_login() {
    let args = parse_args([
        "jcode",
        "login",
        "--provider",
        "copilot",
        "--github-host",
        "example.ghe.com",
    ])
    .unwrap();
    assert!(
        matches!(args.command, Some(Command::Login { enterprise_url: Some(host), .. }) if host == "example.ghe.com")
    );
}

#[test]
fn copilot_cancel_rejects_an_enterprise_host() {
    for flag in ["--enterprise-url", "--github-host"] {
        assert!(
            parse_args([
                "jcode",
                "login",
                "copilot",
                "--cancel",
                "--flow-id",
                "one",
                flag,
                "tenant.ghe.com",
            ])
            .is_err()
        );
    }
}

#[test]
fn credential_import_cli_requires_stdin_and_preserves_explicit_provider() {
    for provider in ["openai", "claude"] {
        let args = parse_args([
            "jcode",
            "auth",
            "import",
            "--provider",
            provider,
            "--stdin",
            "--json",
        ])
        .unwrap();
        assert_eq!(args.provider.as_arg_value(), provider);
        assert!(matches!(
            args.command,
            Some(Command::Auth(AuthCommand::Import {
                stdin: true,
                json: true
            }))
        ));
    }
    for args in [
        vec!["jcode", "auth", "import", "--provider", "openai"],
        vec!["jcode", "auth", "import", "--stdin", "--token", "secret"],
        vec!["jcode", "auth", "import", "--stdin", "--overwrite"],
    ] {
        assert!(parse_args(args).is_err());
    }
}

#[test]
fn claude_login_oauth_flag_parses_and_conflicts_with_claude_code() {
    let args = parse_args(["jcode", "login", "--provider", "claude", "--oauth"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Login {
            oauth: true,
            claude_code: false,
            ..
        })
    ));
    assert!(
        parse_args([
            "jcode",
            "login",
            "--provider",
            "claude",
            "--oauth",
            "--claude-code",
        ])
        .is_err()
    );
}

#[test]
fn claude_code_provider_and_login_parse() {
    // `claude-code` is its own provider, never the native Claude choice.
    let args = parse_args(["jcode", "--provider", "claude-code", "run", "hi"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::ClaudeCode);
    let args = parse_args(["jcode", "--provider", "claude"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Claude);

    let args = parse_args([
        "jcode",
        "login",
        "--provider",
        "claude-code",
        "--account",
        "personal",
    ])
    .unwrap();
    // `login --provider X` sets the global provider (the dispatcher falls
    // back to it when the positional is absent).
    assert_eq!(args.provider, ProviderChoice::ClaudeCode);
    match args.command {
        Some(Command::Login { account, .. }) => {
            assert_eq!(account.as_deref(), Some("personal"));
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args(["jcode", "login", "claude-code"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Login {
            provider: Some(ProviderChoice::ClaudeCode),
            ..
        })
    ));
}
