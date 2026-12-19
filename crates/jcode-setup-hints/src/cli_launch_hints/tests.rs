// Purpose: Exercise reminder budgets, hook merges, malformed settings and executable quoting.
// Invariants: Use temporary configuration and check that reinstalling preserves unrelated content byte for byte.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/cli_launch_hints/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn inserts_session_start_hook_without_replacing_existing_hooks() {
    let mut value = json!({
        "hooks": {
            "SessionStart": [{
                "matcher": "compact",
                "hooks": [{"type": "command", "command": "echo existing"}]
            }],
            "Stop": [{"hooks": [{"type": "command", "command": "echo stop"}]}]
        }
    });
    let command = "'/trusted/jcode' setup-hotkey --notify-cli-launch claude";
    assert!(upsert_hook(&mut value, command).unwrap());
    assert_eq!(value["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
    assert_eq!(value["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(
        value["hooks"]["SessionStart"][1]["hooks"][0]["command"],
        command
    );
}

#[test]
fn managed_hook_update_is_idempotent() {
    let mut value = json!({});
    let command = "'/trusted/jcode' setup-hotkey --notify-cli-launch codex";
    assert!(upsert_hook(&mut value, command).unwrap());
    assert!(!upsert_hook(&mut value, command).unwrap());
    assert_eq!(value["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
}

#[test]
fn updating_managed_hook_preserves_neighboring_user_handler() {
    let mut value = json!({
        "hooks": {
            "SessionStart": [{
                "matcher": "startup|resume|clear",
                "hooks": [
                    {
                        "type": "command",
                        "command": "jcode setup-hotkey --notify-cli-launch old",
                        "timeout": 30
                    },
                    {"type": "command", "command": "echo user-owned"}
                ]
            }]
        }
    });
    let command = "'/trusted/jcode' setup-hotkey --notify-cli-launch codex";
    assert!(upsert_hook(&mut value, command).unwrap());
    let group = &value["hooks"]["SessionStart"][0];
    assert_eq!(group["matcher"], "startup|resume|clear");
    assert_eq!(group["hooks"].as_array().unwrap().len(), 2);
    assert_eq!(group["hooks"][1]["command"], "echo user-owned");
    assert_eq!(group["hooks"][0]["command"], command);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn missing_notifier_preserves_quota_and_allows_immediate_retry() {
    let dir = tempfile::tempdir().unwrap();
    let _home = jcode_storage::pin_jcode_dir_to(dir.path().to_owned());
    let _path = jcode_env::EnvVarGuard::set("PATH", dir.path());
    let notify = || notify_for_hotkey(CliSource::Claude, "super+;", "Super+;").unwrap();
    notify();
    let state = SetupHintsState::load();
    assert!(state.cli_launch_hint_last_shown.is_empty());
    assert!(state.cli_launch_hint_shown_count.is_empty());

    let notifier = if cfg!(target_os = "macos") {
        "osascript"
    } else {
        "notify-send"
    };
    std::os::unix::fs::symlink("/usr/bin/true", dir.path().join(notifier)).unwrap();
    notify();
    let state = SetupHintsState::load();
    assert!(state.cli_launch_hint_last_shown["claude"] > 0);
    assert_eq!(state.cli_launch_hint_shown_count["claude"], 1);
}

#[test]
fn reminder_policy_spaces_repetitions_and_stops_after_learning() {
    let source = CliSource::Claude;
    let mut state = SetupHintsState::default();
    assert!(should_show(&state, source, "super+;", 1_000));

    state
        .cli_launch_hint_last_shown
        .insert(source.id().to_string(), 1_000);
    state
        .cli_launch_hint_shown_count
        .insert(source.id().to_string(), 1);
    assert!(!should_show(
        &state,
        source,
        "super+;",
        1_000 + REMINDER_COOLDOWN_SECS - 1
    ));
    assert!(should_show(
        &state,
        source,
        "super+;",
        1_000 + REMINDER_COOLDOWN_SECS
    ));

    state
        .launch_hotkey_usage
        .insert("super+;".to_string(), LAUNCH_HOTKEY_LEARNED_USES);
    assert!(!should_show(
        &state,
        source,
        "super+;",
        1_000 + REMINDER_COOLDOWN_SECS
    ));
}

#[test]
fn rejects_malformed_hook_shape_instead_of_clobbering_it() {
    let mut value = json!({"hooks": {"SessionStart": {}}});
    assert!(
        upsert_hook(
            &mut value,
            "'/trusted/jcode' setup-hotkey --notify-cli-launch claude"
        )
        .is_err()
    );
}

#[test]
fn install_hook_preserves_file_content_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(
        &path,
        r#"{
  "theme": "dark",
  "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}]}
}
"#,
    )
    .unwrap();

    install_hook(&path, CliSource::Claude).unwrap();
    let first = std::fs::read(&path).unwrap();
    let parsed: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(parsed["theme"], "dark");
    assert_eq!(parsed["hooks"]["Stop"].as_array().unwrap().len(), 1);
    let command = parsed["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(command.contains(HOOK_COMMAND_MARKER));
    assert!(!command.starts_with("jcode "));

    install_hook(&path, CliSource::Claude).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), first);
}

#[cfg(not(windows))]
#[test]
fn unix_hook_executable_quoting_handles_spaces_and_single_quotes() {
    assert_eq!(
        quote_hook_executable(Path::new("/tmp/Jcode's bin/jcode")),
        "'/tmp/Jcode'\\''s bin/jcode'"
    );
}
