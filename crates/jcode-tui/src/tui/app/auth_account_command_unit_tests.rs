// Purpose: Check command boundaries, named login, SSH arguments and recovery advice.
// Invariants: Preserve labels with spaces and distinguish clearing a setting from a missing argument.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_command_unit_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands_tests.rs
// └── crates/jcode-tui/src/tui/app/auth_types.rs
//! Purpose: check account command parsing and authentication recovery guidance.
use super::*;

#[test]
fn parse_account_doctor_subcommands() {
    assert!(matches!(
        parse_account_command("/account doctor"),
        Some(Ok(AccountCommand::Doctor { provider_id: None }))
    ));
    assert!(matches!(
        parse_account_command("/account openai doctor"),
        Some(Ok(AccountCommand::Doctor { provider_id: Some(provider_id) })) if provider_id == "openai"
    ));
}

#[test]
fn parse_native_jcode_account_actions() {
    assert!(matches!(
        parse_account_command("/account jcode login"),
        Some(Ok(AccountCommand::Login { provider_id })) if provider_id == "jcode"
    ));
    assert!(matches!(
        parse_account_command("/account jcode status"),
        Some(Ok(AccountCommand::JcodeStatus))
    ));
    assert!(matches!(
        parse_account_command("/account jcode manage"),
        Some(Ok(AccountCommand::JcodeManage))
    ));
    assert!(matches!(
        parse_account_command("/account jcode logout"),
        Some(Ok(AccountCommand::JcodeLogout))
    ));
}

#[test]
fn parse_account_command_requires_a_token_boundary() {
    assert!(
        parse_account_command("/accounting").is_none(),
        "/accounting must not be parsed as /account with label `ing`"
    );
    assert!(matches!(
        parse_account_command("/accounts"),
        Some(Ok(AccountCommand::OpenOverlay {
            provider_filter: None
        }))
    ));
}

#[test]
fn named_provider_login_does_not_discard_label() {
    assert!(
        matches!(parse_account_command("/account openai login work team"), Some(Ok(AccountCommand::Add { provider_id, label: Some(label) })) if provider_id == "openai" && label == "work team")
    );
}

#[test]
fn ssh_account_runtime_arguments_preserve_labels_and_clear_values() {
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::Remove {
            provider_id: "openai".into(),
            label: "work confirm".into()
        })
        .unwrap(),
        vec!["remove", "openai", "work confirm"]
    );
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::SetDefaultModel(None)).unwrap(),
        vec!["default-model", "clear"]
    );
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::SetOpenAiFast(true)).unwrap(),
        vec!["openai", "fast", "on"]
    );
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::SetChatGptWeb(false)).unwrap(),
        vec!["openai", "web", "off"]
    );
    assert!(matches!(
        parse_account_command("/accounts openai web on"),
        Some(Ok(AccountCommand::SetChatGptWeb(true)))
    ));
    assert!(matches!(
        parse_account_command("/accounts openai web maybe"),
        Some(Err(_))
    ));
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::SetClaudeCodeCli {
            label: "Work Max".into(),
            enabled: false,
        })
        .unwrap(),
        vec!["claude", "cli", "Work Max", "off"]
    );
    assert_eq!(
        ssh_account_runtime_args(&AccountCommand::Doctor { provider_id: None }).unwrap(),
        vec!["doctor"]
    );
    assert!(
        ssh_account_runtime_args(&AccountCommand::Add {
            provider_id: "openai".into(),
            label: Some("work".into())
        })
        .is_none()
    );
}

#[test]
fn render_auth_doctor_markdown_includes_recovery_steps() {
    let _guard = crate::storage::lock_test_env();
    let markdown = render_auth_doctor_markdown(Some("openai"));
    assert!(markdown.contains("OpenAI (openai)"));
    assert!(markdown.contains("Next steps"));
    assert!(markdown.contains("jcode login --provider openai"));
    assert!(markdown.contains("Review current state: jcode auth status --json"));
}
