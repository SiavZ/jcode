// Purpose: Load the command test modules and check run reports, Tailscale names and version output.
// Invariants: Shared fixtures are imported here so nested test modules reach them through their parent.
// Outbound module/file tree:
// src/cli/commands_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── external: tokio_stream [test]
// ├── src/cli/commands.rs
// ├── src/cli/commands/report_info.rs
// ├── src/cli/commands/tests/auth_test_planning.rs
// ├── src/cli/commands/tests/auto_poke_followups.rs
// ├── src/cli/commands/tests/background_completions.rs
// ├── src/cli/commands/tests/cloud_sessions_tests.rs
// ├── src/cli/commands/tests/delivery_followup.rs
// ├── src/cli/commands/tests/fixtures.rs
// ├── src/cli/commands/tests/memory_tests.rs
// ├── src/cli/commands/tests/ndjson_metadata_tests.rs
// ├── src/cli/commands/tests/one_shot_sessions.rs
// ├── src/cli/commands/tests/provider_listing.rs
// ├── src/cli/commands/tests/run_dependencies.rs
// ├── src/cli/commands/tests/run_output_modes.rs
// └── src/cli/commands/tests/session_routing.rs
use super::*;
use crate::auth::{AuthState, AuthStatus, ProviderAuth};
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::ModelRoute;
use crate::provider::{EventStream, Provider};
use crate::todo::ConfidenceState;
use crate::tool::Registry;
use async_trait::async_trait;
use std::io::{Read, Write};
use std::sync::Arc;
use tokio::sync::mpsc as tokio_mpsc;
use tokio_stream::wrappers::ReceiverStream;

#[path = "commands/tests/auth_test_planning.rs"]
mod auth_test_planning;
#[path = "commands/tests/auto_poke_followups.rs"]
mod auto_poke_followups;
#[path = "commands/tests/background_completions.rs"]
mod background_completions;
#[path = "commands/tests/fixtures.rs"]
mod fixtures;
#[path = "commands/tests/one_shot_sessions.rs"]
mod one_shot_sessions;
#[path = "commands/tests/provider_listing.rs"]
mod provider_listing;
#[path = "commands/tests/run_dependencies.rs"]
mod run_dependencies;

use fixtures::{
    OpenRouterSlotProvider, SavedEnv, TestProvider, dependency_todo, run_delivery_goal, test_todo,
};

#[path = "commands/tests/delivery_followup.rs"]
mod delivery_followup;

#[test]
fn run_report_names_local_profile_instead_of_openrouter_slot() {
    // Ollama/LM Studio share the OpenRouter transport slot (#804).
    assert_eq!(
        run_report_provider_name(&OpenRouterSlotProvider, Some("ollama")),
        "ollama"
    );
    assert_eq!(
        run_report_provider_name(&OpenRouterSlotProvider, Some("lmstudio")),
        "lmstudio"
    );
    // Public OpenRouter and unknown identities keep the slot id.
    assert_eq!(
        run_report_provider_name(&OpenRouterSlotProvider, Some("openrouter")),
        "openrouter"
    );
    assert_eq!(
        run_report_provider_name(&OpenRouterSlotProvider, None),
        "openrouter"
    );
    assert_eq!(
        run_report_provider_name(&OpenRouterSlotProvider, Some("  ")),
        "openrouter"
    );
    // Other providers keep their established name.
    assert_eq!(
        run_report_provider_name(&TestProvider, Some("openai-api")),
        "test"
    );
}

#[test]
fn test_parse_tailscale_dns_name_trims_trailing_dot() {
    let payload = br#"{"Self":{"DNSName":"yashmacbook.tailabc.ts.net."}}"#;
    let parsed = parse_tailscale_dns_name(payload);
    assert_eq!(parsed.as_deref(), Some("yashmacbook.tailabc.ts.net"));
}

#[test]
fn test_parse_tailscale_dns_name_handles_missing_or_empty() {
    let missing = br#"{"Self":{}}"#;
    assert!(parse_tailscale_dns_name(missing).is_none());

    let empty = br#"{"Self":{"DNSName":"   "}}"#;
    assert!(parse_tailscale_dns_name(empty).is_none());
}

#[test]
fn test_parse_tailscale_dns_name_invalid_json() {
    assert!(parse_tailscale_dns_name(b"not-json").is_none());
}

#[test]
fn version_command_plain_output_includes_core_fields() {
    let report = super::report_info::VersionReport {
        version: "v1.2.3 (abc1234)".to_string(),
        semver: "1.2.3".to_string(),
        base_semver: "1.2.0".to_string(),
        update_semver: "1.2.0".to_string(),
        git_hash: "abc1234".to_string(),
        git_tag: "v1.2.3".to_string(),
        build_time: "2026-03-18 18:00:00 +0000".to_string(),
        git_date: "2026-03-18 17:59:00 +0000".to_string(),
        release_build: false,
    };
    let text = format!(
        "version\t{}\nsemver\t{}\nbase_semver\t{}\nupdate_semver\t{}\ngit_hash\t{}\ngit_tag\t{}\nbuild_time\t{}\ngit_date\t{}\nrelease_build\t{}\n",
        report.version,
        report.semver,
        report.base_semver,
        report.update_semver,
        report.git_hash,
        report.git_tag,
        report.build_time,
        report.git_date,
        report.release_build
    );

    assert!(text.contains("version\tv1.2.3 (abc1234)"));
    assert!(text.contains("semver\t1.2.3"));
    assert!(text.contains("git_hash\tabc1234"));
    assert!(text.contains("release_build\tfalse"));
}

#[path = "commands/tests/session_routing.rs"]
mod session_routing;

#[path = "commands/tests/run_output_modes.rs"]
mod run_output_modes;

#[test]
fn pair_list_accepts_a_non_ascii_apns_token() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME"]);
    let temp = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    // Byte 16 falls inside the two-byte character.
    let token = format!("{}é", "a".repeat(15));
    let mut registry = crate::gateway::DeviceRegistry::default();
    registry.pair_device("id".into(), "phone".into(), Some(token));
    registry.save().unwrap();

    run_pair_command(true, None).unwrap();
}

/// The gateway checks a code against the saved registry, so a code that was only
/// printed pairs nothing.
#[test]
fn pair_saves_the_code_it_prints_and_revoke_removes_the_device() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME"]);
    let temp = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    let mut registry = crate::gateway::DeviceRegistry::default();
    for id in ["phone-1", "phone-2"] {
        registry.pair_device(id.into(), format!("name of {id}"), None);
    }
    registry.save().unwrap();

    run_pair_command(false, None).unwrap();
    run_pair_command(false, Some("phone-1".into())).unwrap();

    let mut saved = crate::gateway::DeviceRegistry::load();
    let devices: Vec<_> = saved.devices.iter().map(|device| &device.id).collect();
    assert_eq!(devices, ["phone-2"]);
    assert_eq!(saved.pending_codes.len(), 1, "the printed code");
    let code = saved.pending_codes[0].code.clone();
    assert!(saved.validate_code(&code));
}

/// A registry that cannot be read is an error, and is not replaced by an empty one.
#[test]
fn pair_keeps_a_registry_it_cannot_read() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME"]);
    let temp = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    let path = temp.path().join("devices.json");
    std::fs::write(&path, "{\"devices\": [").unwrap();
    assert!(run_pair_command(false, None).is_err());
    assert!(run_pair_command(false, Some("phone".into())).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"devices\": [");
}

#[test]
fn run_explains_failover_offer_without_resending() {
    let prompt = crate::provider::ProviderFailoverPrompt {
        from_provider: "prof-a:glm-5.3".to_string(),
        from_label: "prof-a".to_string(),
        to_provider: "prof-b:glm-5.3".to_string(),
        to_label: "prof-b (glm-5.3)".to_string(),
        target_route: Some("prof-b:glm-5.3".to_string()),
        reason: "out of credit (HTTP 402: Insufficient credits)".to_string(),
        estimated_input_chars: 40,
        estimated_input_tokens: 10,
    };
    let text = format!(
        "{:#}",
        explain_run_failover_prompt(anyhow::anyhow!(prompt.to_error_message()))
    );
    assert!(!text.contains("[jcode-provider-failover]"), "{text}");
    assert!(text.contains("prof-a is out of credit"), "{text}");
    assert!(text.contains("did not resend"), "{text}");
    assert!(text.contains("--model prof-b:glm-5.3"), "{text}");

    let other = format!("{:#}", explain_run_failover_prompt(anyhow::anyhow!("boom")));
    assert_eq!(other, "boom");
}
#[path = "commands/tests/cloud_sessions_tests.rs"]
mod cloud_sessions;
#[path = "commands/tests/ndjson_metadata_tests.rs"]
mod ndjson_metadata;

#[path = "commands/tests/memory_tests.rs"]
mod memory;
