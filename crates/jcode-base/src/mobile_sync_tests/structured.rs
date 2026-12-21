// Purpose: Check visible text, tool cards, session identifiers and schema upgrade replays.
// Invariants: Exclude reasoning and verify changed structured input invalidates progress even when legacy prose is unchanged.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync_tests/structured.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync/tools.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn wire_messages_keep_visible_text_and_skip_hidden() {
    let mut session = Session::create_with_id("s1".into(), None, None);
    session.messages = vec![
        msg(
            Role::User,
            vec![ContentBlock::Text {
                text: "hi".into(),
                cache_control: None,
            }],
        ),
        msg(
            Role::Assistant,
            vec![ContentBlock::Reasoning {
                text: "secret".into(),
            }],
        ),
        msg(
            Role::Assistant,
            vec![
                ContentBlock::Text {
                    text: "running".into(),
                    cache_control: None,
                },
                ContentBlock::ToolUse {
                    id: "t".into(),
                    name: "bash".into(),
                    input: serde_json::json!({"command": "ls"}),
                    thought_signature: None,
                },
            ],
        ),
        msg(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "t".into(),
                content: "x".repeat(MAX_TOOL_RESULT_CHARS + 10),
                is_error: None,
            }],
        ),
    ];
    let wire = wire_messages(&session, 0);
    assert_eq!(
        wire.iter().map(|m| m.seq).collect::<Vec<_>>(),
        vec![0, 2, 3]
    );
    assert_eq!(wire[0].role, "user");
    assert_eq!(wire[1].text, "running\n\n🔧 bash: ls");
    assert_eq!(wire[2].role, "tool");
    assert!(wire[2].text.ends_with("(truncated)"));
    assert!(!wire.iter().any(|m| m.text.contains("secret")));
    assert_eq!(wire_messages(&session, 3).len(), 1);
}

#[test]
fn session_ids_are_validated() {
    assert!(valid_session_id("session_abc-123.x"));
    assert!(!valid_session_id("bad id"));
    assert!(!valid_session_id(""));
}

#[test]
fn structured_wire_matches_mobile_cloud_card_fixture_and_hides_reasoning() {
    let mut session = Session::create_with_id("tool-fixture".into(), None, None);
    let call = |id: &str| ContentBlock::ToolUse {
        id: id.into(),
        name: "bash".into(),
        input: serde_json::json!({"command":"ls"}),
        thought_signature: Some("private signature".into()),
    };
    session.messages = vec![
        msg(Role::User, vec![text_block("go".into())]),
        msg(
            Role::Assistant,
            vec![ContentBlock::Reasoning {
                text: "private thinking".into(),
            }],
        ),
        msg(
            Role::Assistant,
            vec![
                text_block("on it".into()),
                call("a"),
                call("b"),
                text_block("<system-reminder>private reminder</system-reminder>".into()),
            ],
        ),
        msg(
            Role::User,
            vec![
                ContentBlock::ToolResult {
                    tool_use_id: "a".into(),
                    content: "x".into(),
                    is_error: None,
                },
                ContentBlock::ToolResult {
                    tool_use_id: "b".into(),
                    content: "y".into(),
                    is_error: Some(false),
                },
            ],
        ),
        msg(Role::Assistant, vec![text_block("**done**".into())]),
    ];
    let actual = serde_json::to_value(wire_messages(&session, 0)).unwrap();
    // Same fixture as mobile's structured_sync_matches_cloud_history_tool_phases.
    let expected = serde_json::json!([
        {"seq":0,"role":"user","text":"go"},
        {"seq":2,"role":"assistant","text":"on it\n\n🔧 bash: ls\n\n🔧 bash: ls",
         "display_text":"on it","tool_calls":[
             {"id":"a","name":"bash","input":{"command":"ls"}},
             {"id":"b","name":"bash","input":{"command":"ls"}}]},
        {"seq":3,"role":"tool","text":"x\n\ny","display_text":"","tool_results":[
            {"tool_use_id":"a","content":"x","is_error":false},
            {"tool_use_id":"b","content":"y","is_error":false}]},
        {"seq":4,"role":"assistant","text":"**done**"}
    ]);
    assert_eq!(actual, expected);
    assert!(!actual.to_string().contains("private"));
    session.messages[3].content = vec![ContentBlock::ToolResult {
        tool_use_id: "a".into(),
        content: "failed".into(),
        is_error: Some(true),
    }]
    .into();
    assert!(wire_messages(&session, 3)[0].tool_results[0].is_error);
}

#[test]
fn inline_html_wire_preserves_a_full_document_or_no_preview() {
    let rendered = |html: &str| {
        let mut session = Session::create_with_id("preview".into(), None, None);
        session.messages = vec![
            msg(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "card".into(),
                    name: "inline_html".into(),
                    input: serde_json::json!({"title":"XPS", "html":html, "unrelated":"private"}),
                    thought_signature: None,
                }],
            ),
            msg(
                Role::User,
                vec![ContentBlock::ToolResult {
                    tool_use_id: "card".into(),
                    content: "Interactive preview ready.".into(),
                    is_error: Some(false),
                }],
            ),
        ];
        wire_messages(&session, 0)
    };
    let html = "<button title=\"☑\">XPS</button>\n".repeat(1000);
    let wire = rendered(&html);
    assert_eq!(
        wire[0].tool_calls[0].input,
        serde_json::json!({"title":"XPS", "html":html})
    );
    assert_eq!(
        wire[1].tool_results[0].tool_use_id,
        wire[0].tool_calls[0].id
    );
    assert!(!wire[0].text.contains("<button"));
    for oversized in [
        "x".repeat(MAX_STRUCTURED_BYTES),
        "\0".repeat(MAX_STRUCTURED_BYTES / 2),
    ] {
        assert!(rendered(&oversized)[0].tool_calls.is_empty());
    }
}

#[test]
fn structured_wire_bounds_inputs_counts_ids_and_total_bytes() {
    let ordinary = serde_json::json!({"path":"界🦀/file","limit":7});
    assert_eq!(bounded_tool_input(&ordinary), ordinary);
    let huge = serde_json::json!({"command":"界🦀".repeat(MAX_TOOL_INPUT_BYTES)});
    let preview = bounded_tool_input(&huge);
    assert!(preview.as_str().unwrap().ends_with("(truncated)"));
    assert!(serde_json::to_vec(&preview).unwrap().len() < 2 * MAX_TOOL_INPUT_BYTES + 128);
    let call = |id: String, input: serde_json::Value| ContentBlock::ToolUse {
        id,
        name: "bash".into(),
        input,
        thought_signature: None,
    };
    let mut session = Session::create_with_id("tool-bounds".into(), None, None);
    session.messages = vec![msg(Role::Assistant, vec![call("a".into(), huge)])];
    let wire = wire_messages(&session, 0);
    assert_eq!(wire[0].tool_calls[0].input, preview);
    for blocks in [
        vec![call(
            "x".repeat(MAX_TOOL_ID_BYTES + 1),
            serde_json::Value::Null,
        )],
        (0..=MAX_STRUCTURED_TOOLS)
            .map(|i| call(i.to_string(), serde_json::Value::Null))
            .collect(),
        (0..MAX_STRUCTURED_TOOLS)
            .map(|i| ContentBlock::ToolResult {
                tool_use_id: i.to_string(),
                content: "🦀".repeat(MAX_TOOL_RESULT_CHARS + 10),
                is_error: None,
            })
            .collect(),
    ] {
        session.messages[0].content = blocks.into();
        let wire = wire_messages(&session, 0);
        assert_eq!(
            wire[0].display_text, None,
            "oversized metadata must retain legacy summaries"
        );
        assert!(wire[0].tool_calls.is_empty() && wire[0].tool_results.is_empty());
        assert!(!wire[0].text.is_empty());
    }
    session.messages[0].content = vec![ContentBlock::ToolResult {
        tool_use_id: "a".into(),
        content: "🦀".repeat(MAX_TOOL_RESULT_CHARS + 10),
        is_error: Some(true),
    }]
    .into();
    let wire = wire_messages(&session, 0);
    assert!(wire[0].tool_results[0].content.ends_with("(truncated)"));
    assert!(wire[0].tool_results[0].content.chars().count() < MAX_TOOL_RESULT_CHARS + 32);
}

#[test]
fn structured_wire_epoch_invalidates_image_only_progress_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.json");
    std::fs::write(&path, b"{}").unwrap();
    let current = session_revision(&path).unwrap().transcript;
    let mut image_only = current;
    image_only[1] ^= 1_u64 << 62;
    assert_ne!(
        current, image_only,
        "old unchanged progress must reupload tools"
    );
    assert_eq!(current[1], 2 ^ (3_u64 << 62));
    assert_eq!(
        session_revision(&path).unwrap().transcript,
        current,
        "new epoch is stable after upload"
    );
}

#[tokio::test]
async fn structured_wire_version_replays_unchanged_snapshots_once() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let _env = TestEnv::set(&[
        ("JCODE_HOME", home.path().as_os_str()),
        ("JCODE_API_KEY", std::ffi::OsStr::new("test-key")),
        ("JCODE_API_BASE", std::ffi::OsStr::new(&base)),
    ]);
    let mut session = Session::create_with_id("schema-replay".into(), None, None);
    session.is_debug = false; // Model an ordinary user record inside this private fixture.
    session.messages = vec![msg(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "call-read".into(),
            name: "read".into(),
            input: serde_json::json!({"path":"README.md"}),
            thought_signature: None,
        }],
    )];
    session.save().unwrap();
    DIRTY_SESSIONS.lock().unwrap().clear();
    let path = home.path().join("sessions/schema-replay.json");
    let revision = session_revision(&path).unwrap().transcript;
    // Even an identical fingerprint must not suppress a schema upgrade replay.
    let fingerprint = wire_fingerprint(&wire_messages(&session, 0), 1);
    let progress: SessionProgress = serde_json::from_value(serde_json::json!({
        "uploaded": 1, "mtime_ms": session_revision(&path).unwrap().mtime_ms(),
        "revision": revision, "fingerprint": fingerprint,
    }))
    .unwrap();
    assert_eq!(progress.wire_version, 0);
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    sync_pass(&reqwest::Client::new(), false).await.unwrap();
    commit_progress(
        load_state().generation,
        &BTreeMap::from([(session.id.clone(), progress)]),
    )
    .unwrap();
    assert_eq!(load_state().sessions[&session.id].revision, Some(revision));
    let client = reqwest::Client::new();
    let (report, body) = sync_and_capture(&client, &listener).await;
    assert_eq!(body["messages"][0]["seq"], 0);
    assert_eq!(
        body["messages"][0]["tool_calls"][0]["input"]["path"],
        "README.md"
    );
    assert_eq!(report.messages_uploaded, 1);
    assert_eq!(report.sessions_uploaded, 1);
    let state = load_state();
    assert_eq!(state.sessions[&session.id].wire_version, WIRE_VERSION);
    assert_eq!(state.sessions[&session.id].revision, Some(revision));
    assert_eq!(session_revision(&path).unwrap().transcript, revision);
    assert_eq!(sync_once(&client).await.unwrap(), SyncReport::default());
    assert!(
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
    DIRTY_SESSIONS.lock().unwrap().clear();
}

#[test]
fn structured_input_changes_invalidate_synced_fingerprint_without_changing_legacy_summary() {
    let mut session = Session::create_with_id("tool-hash".into(), None, None);
    let call = |limit: usize| ContentBlock::ToolUse {
        id: "a".into(),
        name: "read".into(),
        input: serde_json::json!({"intent":"inspect file","limit":limit}),
        thought_signature: None,
    };
    session.messages = vec![msg(Role::Assistant, vec![call(10)])];
    let before = wire_messages(&session, 0);
    session.messages[0].content = vec![call(20)].into();
    let after = wire_messages(&session, 0);
    assert_eq!(before[0].text, after[0].text);
    assert_ne!(wire_fingerprint(&before, 1), wire_fingerprint(&after, 1));
}
