// Purpose: Check telemetry, model, version, usage, auth and provider subcommands.
// Invariants: Every documented provider alias keeps parsing.
// Outbound module/file tree:
// src/cli/args/tests/reports_and_providers.rs
// └── src/cli/args/tests.rs
use super::*;

#[test]
fn telemetry_subcommands_parse() {
    let status = parse_args(["jcode", "telemetry", "status", "--json"])
        .expect("telemetry status should parse");
    assert!(matches!(
        status.command,
        Some(Command::Telemetry(TelemetryCommand::Status { json: true }))
    ));

    let enable =
        parse_args(["jcode", "telemetry", "enable"]).expect("telemetry enable should parse");
    assert!(matches!(
        enable.command,
        Some(Command::Telemetry(TelemetryCommand::Enable))
    ));

    let disable =
        parse_args(["jcode", "telemetry", "disable"]).expect("telemetry disable should parse");
    assert!(matches!(
        disable.command,
        Some(Command::Telemetry(TelemetryCommand::Disable))
    ));
}

#[test]
fn test_provider_choice_aliases_parse() {
    let args = parse_args(["jcode", "--provider", "z.ai", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Zai);

    let args = parse_args(["jcode", "--provider", "kimi-for-coding", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Kimi);

    let args = parse_args(["jcode", "--provider", "cerebrascode", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Cerebras);

    let args = parse_args(["jcode", "--provider", "compat", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::OpenaiCompatible);

    let args = parse_args(["jcode", "--provider", "bailian", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::AlibabaCodingPlan);

    let args = parse_args(["jcode", "--provider", "together", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::TogetherAi);

    let args = parse_args(["jcode", "--provider", "grok", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Xai);

    let args = parse_args(["jcode", "--provider", "grok-build"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::GrokBuild);

    let args = parse_args(["jcode", "--provider", "claude-code"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::ClaudeCode);

    let args = parse_args(["jcode", "--provider", "cgc", "run", "smoke"]).unwrap();
    assert_eq!(args.provider, ProviderChoice::Comtegra);
}

#[test]
fn model_list_subcommand_parses() {
    let args = parse_args(["jcode", "model", "list", "--json", "--verbose", "--efforts"]).unwrap();
    match args.command {
        Some(Command::Model(ModelCommand::List {
            json,
            verbose,
            efforts,
        })) => {
            assert!(efforts);
            assert!(json);
            assert!(verbose);
        }
        other => panic!("unexpected command: {:?}", other),
    }

    let args = parse_args([
        "jcode",
        "cloud",
        "sessions",
        "dashboard",
        "--limit",
        "10",
        "--open",
        "--with-view",
        "--user-id",
        "jeremy",
    ])
    .unwrap();

    match args.command {
        Some(Command::Cloud(CloudCommand::Sessions {
            action:
                CloudSessionsCommand::Dashboard {
                    limit,
                    output,
                    open,
                    with_view,
                    jade,
                },
        })) => {
            assert_eq!(limit, 10);
            assert!(output.is_none());
            assert!(open);
            assert!(with_view);
            assert_eq!(jade.user_id, "jeremy");
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn version_subcommand_parses() {
    let args = parse_args(["jcode", "version", "--json"]).unwrap();
    match args.command {
        Some(Command::Version { json }) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn usage_subcommand_parses() {
    let args = parse_args(["jcode", "usage", "--json"]).unwrap();
    match args.command {
        Some(Command::Usage { json }) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn auth_status_subcommand_parses() {
    let args = parse_args(["jcode", "auth", "status", "--json"]).unwrap();
    match args.command {
        Some(Command::Auth(AuthCommand::Status { json })) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn auth_doctor_subcommand_parses() {
    let args = parse_args(["jcode", "auth", "doctor", "openai", "--validate", "--json"]).unwrap();
    match args.command {
        Some(Command::Auth(AuthCommand::Doctor {
            provider,
            validate,
            json,
        })) => {
            assert_eq!(provider.as_deref(), Some("openai"));
            assert!(validate);
            assert!(json);
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn provider_list_subcommand_parses() {
    let args = parse_args(["jcode", "provider", "list", "--json"]).unwrap();
    match args.command {
        Some(Command::Provider(ProviderCommand::List { json })) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn provider_current_subcommand_parses() {
    let args = parse_args(["jcode", "provider", "current", "--json"]).unwrap();
    match args.command {
        Some(Command::Provider(ProviderCommand::Current { json })) => assert!(json),
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn provider_add_subcommand_parses_agent_friendly_flags() {
    let args = parse_args([
        "jcode",
        "provider",
        "add",
        "my-api",
        "--base-url",
        "https://llm.example.com/v1",
        "--model",
        "model-a",
        "--context-window",
        "128000",
        "--api-key-stdin",
        "--auth",
        "bearer",
        "--set-default",
        "--json",
    ])
    .unwrap();

    match args.command {
        Some(Command::Provider(ProviderCommand::Add {
            name,
            base_url,
            model,
            context_window,
            api_key_stdin,
            auth,
            set_default,
            json,
            ..
        })) => {
            assert_eq!(name, "my-api");
            assert_eq!(base_url, "https://llm.example.com/v1");
            assert_eq!(model, "model-a");
            assert_eq!(context_window, Some(128000));
            assert!(api_key_stdin);
            assert_eq!(auth, Some(ProviderAuthArg::Bearer));
            assert!(set_default);
            assert!(json);
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

/// Contract test for the onboarding agent-repair brief (see
/// `jcode-tui::tui::app::onboarding_repair::build_repair_brief`). The brief
/// tells a coding agent to run these exact commands to diagnose and fix a
/// failed login. If any flag here stops parsing, the brief would hand the agent
/// a broken command, so this guards the agent-facing CLI contract.
#[test]
fn onboarding_repair_brief_commands_are_valid_cli() {
    // Diagnose.
    parse_args(["jcode", "auth-test", "--provider", "openai", "--json"])
        .expect("auth-test --provider --json must parse");
    parse_args(["jcode", "auth-test", "--all-configured", "--json"])
        .expect("auth-test --all-configured --json must parse");
    parse_args(["jcode", "auth", "doctor"]).expect("auth doctor must parse");

    // Fix: OAuth and API-key logins.
    parse_args(["jcode", "login", "--provider", "openai"]).expect("login --provider must parse");
    parse_args(["jcode", "login", "--provider", "openai", "--api-key", "k"])
        .expect("login --provider --api-key must parse");

    // Fix: custom OpenAI-compatible endpoint via provider add + key on stdin.
    parse_args([
        "jcode",
        "provider",
        "add",
        "my-endpoint",
        "--base-url",
        "https://api.example.com/v1",
        "--model",
        "some-model",
        "--api-key-stdin",
    ])
    .expect("provider add --base-url --model --api-key-stdin must parse");
}
