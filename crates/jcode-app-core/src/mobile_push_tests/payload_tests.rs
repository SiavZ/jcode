// Purpose: Verify push payload serialization, headline labels, failover wording, truncation, needs-input detection and todo indicators.
// Invariants: Keep turn ids JavaScript-safe, labels bounded with progress and runtime retained, and cancelled or empty plans out of todo counts.
// Outbound module/file tree:
// crates/jcode-app-core/src/mobile_push_tests/payload_tests.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/mobile_push_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn mobile_push_payload_serializes_per_contract() {
    let p = build_payload(
        PushKind::TurnDone,
        "session_x",
        Some(" Fix login "),
        "Done.\n\nAll   tests pass",
        Some(42),
    );
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "kind": "turn_done",
            "session_id": "session_x",
            "session_title": "Fix login",
            "body": "Done. All tests pass",
            "turn_id": 42
        })
    );
}

#[test]
fn mobile_push_session_and_time_then_progress_and_prompt_then_reply() {
    let labels = PushLabels {
        origin: Some("XPS 14".to_string()),
        repo: Some("jcode-mobile".to_string()),
        elapsed: Some(Duration::from_secs(252)),
        todos: Some(crate::agents_status::TodoProgress {
            done: 3,
            active: 1,
            total: 4,
        }),
        prompt: Some("Can you fix\n the login bug?".into()),
    };
    let p = build_payload_with(
        PushKind::TurnDone,
        "session_x",
        Some("🔑 Fix login"),
        "Fixed token refresh. All 12 tests pass.",
        Some(7),
        &labels,
    );
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::json!({
            "kind": "turn_done",
            "session_id": "session_x",
            "session_title": "Fix login · 4m 12s",
            "session_name": "3/4 Can you fix the login bug?",
            "body": "Fixed token refresh. All 12 tests pass.",
            "turn_id": 7,
            "origin": "XPS 14",
            "repo": "jcode-mobile",
            "duration_secs": 252
        })
    );
    // Cloud sessions, wakes without a run time, and sessions outside a repo.
    let cloud = PushLabels {
        origin: Some("Cloud".to_string()),
        ..PushLabels::default()
    };
    let p = build_payload_with(PushKind::Wake, "s", Some("Nightly"), "x", None, &cloud);
    assert_eq!(p.session_title.as_deref(), Some("Nightly"));
    assert_eq!(p.subtitle, None);
    assert_eq!(p.duration_secs, None);
    // A question at the end still reports how long the turn ran.
    let p = build_payload_with(
        PushKind::TurnDone,
        "s",
        Some("T"),
        "Done.\n\nShould I deploy it now?",
        None,
        &labels,
    );
    assert_eq!(p.kind, PushKind::NeedsInput);
    assert_eq!(p.session_title.as_deref(), Some("T · 4m 12s"));
    assert_eq!(
        p.subtitle.as_deref(),
        Some("3/4 Can you fix the login bug?")
    );
    assert_eq!(p.body, "Should I deploy it now?");
    // Labels never push the title or body past the API's limits.
    let long = "word ".repeat(60);
    let p = build_payload_with(PushKind::TurnError, "s", Some(&long), &long, None, &labels);
    let title = p.session_title.unwrap();
    assert!(title.chars().count() <= 120);
    assert!(title.ends_with("… · 4m 12s"));
    assert_eq!(
        p.subtitle.as_deref(),
        Some("3/4 Can you fix the login bug?")
    );
    assert!(p.body.chars().count() <= BODY_MAX_CHARS);
    assert!(p.body.starts_with("word word"));
}

#[test]
fn mobile_push_failover_prompt_reads_as_plain_words() {
    let prompt = jcode_provider_core::failover::ProviderFailoverPrompt {
        from_provider: "claude".into(),
        from_label: "Anthropic (claude-fox)".into(),
        to_provider: "claude".into(),
        to_label: "Anthropic (claude-otter)".into(),
        target_route: None,
        reason: "503".into(),
        estimated_input_chars: 676703,
        estimated_input_tokens: 169175,
    };
    let p = build_payload(
        PushKind::TurnError,
        "s",
        Some("T"),
        &prompt.to_error_message(),
        None,
    );
    assert_eq!(
        p.body,
        "Anthropic (claude-fox) is unavailable. Open the session to continue on Anthropic (claude-otter)."
    );
}

#[test]
fn mobile_push_machine_and_repo_labels() {
    assert_eq!(
        machine_label(Some("XPS 14 DA14260\n"), Some("xps14")),
        "XPS 14"
    );
    assert_eq!(machine_label(Some("MacBook Pro"), None), "MacBook Pro");
    // A product name that is only a SKU, or a board placeholder, says
    // nothing: use the hostname.
    assert_eq!(
        machine_label(Some("20XW00FPUS"), Some("carbon.lan\n")),
        "carbon"
    );
    assert_eq!(
        machine_label(Some("System Product Name"), Some("tower")),
        "tower"
    );
    assert_eq!(machine_label(None, Some("localhost")), "Local");
    assert_eq!(machine_label(None, None), "Local");

    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("my-repo");
    let nested = repo.join("crates").join("core");
    std::fs::create_dir_all(&nested).unwrap();
    // No repository above it: the directory names itself.
    assert_eq!(repo_label(&nested).as_deref(), Some("core"));
    std::fs::create_dir(repo.join(".git")).unwrap();
    assert_eq!(repo_label(&nested).as_deref(), Some("my-repo"));
    assert_eq!(repo_label(&repo).as_deref(), Some("my-repo"));
    assert_eq!(repo_label(std::path::Path::new("/")), None);
    if let Some(home) = jcode_env::home_dir() {
        assert_eq!(repo_label(&home), None);
    }
}

#[test]
fn mobile_push_payload_defaults_and_truncation() {
    let p = build_payload(PushKind::NeedsInput, "s", Some("  "), "", None);
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["kind"], "needs_input");
    assert_eq!(v["session_title"], "jcode");
    assert!(v.get("session_name").is_none());
    assert!(v.get("turn_id").is_none());
    assert_eq!(v["body"], "Waiting for your input");
    let long = "a".repeat(500);
    let p = build_payload(PushKind::TurnError, "s", None, &long, None);
    assert_eq!(p.body.chars().count(), BODY_MAX_CHARS);
    assert_eq!(
        serde_json::to_value(PushKind::Wake).unwrap(),
        serde_json::json!("wake")
    );
}

#[test]
fn mobile_push_turn_id_is_js_safe() {
    let p = build_payload(
        PushKind::TurnDone,
        "s",
        None,
        "ok",
        Some(8338987288606337570),
    );
    assert!(p.turn_id.unwrap() < (1 << 53));
    assert_eq!(
        build_payload(PushKind::TurnDone, "s", None, "ok", Some(42)).turn_id,
        Some(42)
    );
}

#[test]
fn mobile_push_answer_uses_lead_paragraph_as_plain_text() {
    let answer = "## Summary\n\nFixed the **login** bug in `auth.rs`; all 12 tests pass.\n\n- detail one\n- detail two\n\n```rust\nfn x() {}\n```";
    let p = build_payload(PushKind::TurnDone, "s", Some("Fix `login`"), answer, None);
    assert_eq!(p.body, "Fixed the login bug in auth.rs; all 12 tests pass.");
    assert_eq!(p.session_title.as_deref(), Some("Fix login"));
    assert_eq!(p.subtitle, None);
    let bullets = "- Updated parser\n- Added tests\n- Shipped v2 to production servers today";
    assert_eq!(
        build_payload(PushKind::TurnDone, "s", None, bullets, None).body,
        "Updated parser. Added tests. Shipped v2 to production servers today"
    );
}

#[test]
fn mobile_push_trailing_question_becomes_needs_input() {
    let p = build_payload(
        PushKind::TurnDone,
        "s",
        None,
        "I found two options.\n\nShould I use OAuth or a password?",
        None,
    );
    assert_eq!(p.kind, PushKind::NeedsInput);
    assert_eq!(p.body, "Should I use OAuth or a password?");
    let p = build_payload(
        PushKind::TurnDone,
        "s",
        None,
        "Done. Want me to deploy it?",
        None,
    );
    assert_eq!(
        (p.kind, p.body.as_str()),
        (PushKind::NeedsInput, "Want me to deploy it?")
    );
}

#[test]
fn mobile_push_errors_and_wakes_are_readable() {
    let e = r#"Provider request failed: HTTP 529: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
    assert_eq!(
        build_payload(PushKind::TurnError, "s", None, e, None).body,
        "Overloaded (Provider request failed: HTTP 529)"
    );
    let bg = "**Background task** `abc123` · `bash` · ✓ completed · 754.2s · exit 0\n\n```text\nCompiling...\ntest result: ok. 42 passed\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"abc123\"`";
    assert_eq!(
        build_payload(PushKind::Wake, "s", None, bg, None).body,
        "bash completed in 12m 34s: test result: ok. 42 passed"
    );
    let long = "word ".repeat(60);
    let p = build_payload(PushKind::Wake, "s", None, &long, None);
    assert!(p.body.ends_with("word…"));
}

#[test]
fn mobile_push_todos_exclude_cancelled_and_empty_plans() {
    use crate::agents_status::TodoProgress;
    use jcode_task_types::TodoItem;
    let items: Vec<_> = ["completed", "in_progress", "pending", "cancelled"]
        .into_iter()
        .map(|status| TodoItem {
            status: status.into(),
            ..Default::default()
        })
        .collect();
    for (items, expected) in [
        (&items[..], "1/3 Retry"),
        (&items[3..], "Retry"),
        (&[][..], "Retry"),
    ] {
        let labels = PushLabels {
            todos: TodoProgress::from_items(items),
            prompt: Some("Retry".into()),
            ..Default::default()
        };
        let p = build_payload_with(
            PushKind::TurnDone,
            "s",
            Some("Task"),
            "Fixed.",
            None,
            &labels,
        );
        assert_eq!(p.subtitle.as_deref(), Some(expected));
        assert_eq!(p.body, "Fixed.");
    }
    assert_eq!(
        PushLabels::for_session("not-a-real-session", None, None),
        PushLabels::default()
    );
}

#[test]
fn mobile_push_wakes_do_not_repeat_turn_details() {
    let labels = PushLabels {
        prompt: Some("Last question".into()),
        todos: Some(crate::agents_status::TodoProgress {
            done: 1,
            active: 1,
            total: 3,
        }),
        ..Default::default()
    };
    let p = build_payload_with(PushKind::Wake, "s", Some("Task"), "Update", None, &labels);
    assert_eq!(p.session_title.as_deref(), Some("Task"));
    assert_eq!(p.subtitle, None);
}

#[test]
fn mobile_push_prompt_is_latest_human_input_not_internal_continuation() {
    use crate::message::{ContentBlock, Role};
    use crate::session::{Session, StoredDisplayRole};
    let text = |value: &str| ContentBlock::Text {
        text: value.to_string(),
        cache_control: None,
    };
    let mut session = Session::create_with_id("session_push_prompt".into(), None, None);
    session.add_message(Role::User, vec![text("Old question")]);
    let start = session.messages.len();
    session.add_message(Role::User, vec![text("First request")]);
    session.add_message(
        Role::User,
        vec![text(&crate::prompt::with_swarm_user_message_reminder(
            "<transcription>Also check\n the tests</transcription>",
            Some("swarm"),
        ))],
    );
    session.add_message_with_display_role(
        Role::User,
        vec![text("Internal context")],
        Some(StoredDisplayRole::System),
    );
    session.add_message(
        Role::User,
        vec![text(&crate::todo::build_auto_poke_message(1))],
    );
    session.add_message(Role::User, vec![text("[Scheduled task]\ncheck later")]);
    session.add_message(
        Role::User,
        vec![text("🐝 **Swarm await finished**\n\nAll done.")],
    );
    session.add_message(
        Role::User,
        vec![
            text("tool metadata"),
            ContentBlock::ToolResult {
                tool_use_id: "call".into(),
                content: "tool output".into(),
                is_error: None,
            },
        ],
    );
    session.add_message(Role::Assistant, vec![text("Tests passed.")]);
    assert_eq!(
        turn_prompt(&session.messages[start..], "First request").as_deref(),
        Some("Also check the tests")
    );
    assert_eq!(turn_prompt(&session.messages[start + 2..], ""), None);
    session.add_message(
        Role::User,
        vec![ContentBlock::attachment("image/png".into(), "AA==".into())],
    );
    assert_eq!(
        turn_prompt(&session.messages[start..], "First request"),
        None
    );
    assert_eq!(
        turn_prompt(&[], "Early failure").as_deref(),
        Some("Early failure")
    );
    assert_eq!(
        turn_prompt(&[], "<system-reminder>hidden</system-reminder>"),
        None
    );
    assert_eq!(turn_prompt(&[], "<system-reminder>hidden"), None);
}

#[test]
fn mobile_push_long_labels_preserve_progress_and_runtime() {
    let labels = PushLabels {
        origin: Some(" machine\n\t".repeat(100)),
        repo: Some(" repository\n\t".repeat(100)),
        prompt: Some("long prompt\n".repeat(60)),
        elapsed: Some(Duration::from_secs(u64::MAX)),
        todos: Some(crate::agents_status::TodoProgress {
            done: u32::MAX,
            active: 0,
            total: u32::MAX,
        }),
    };
    let payload = build_payload_with(
        PushKind::TurnDone,
        "s",
        Some("Build"),
        "Continue?",
        None,
        &labels,
    );
    let headline = payload.session_title.unwrap();
    assert_eq!(
        headline,
        format!("Build · {}", notification::duration_label(u64::MAX))
    );
    let subtitle = payload.subtitle.unwrap();
    assert!(subtitle.starts_with("4294967295/4294967295 long prompt "));
    assert!(subtitle.chars().count() <= 120);
    assert!(subtitle.ends_with('…'));
    assert!(!subtitle.contains(['\n', '\t']));
    assert_eq!(payload.body, "Continue?");
}
