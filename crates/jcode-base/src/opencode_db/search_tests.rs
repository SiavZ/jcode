// Purpose: Exercise streaming cancellation, Unicode prefiltering, escaped tool text and corrupt parts.
// Invariants: Restrict streamed parts to the requested session and avoid excluding valid decoded text matches.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db/search_tests.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// ├── external: rusqlite [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn opencode_db_prefilter_preserves_unicode_case_matches() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = fixture_path(&dir);
    let f = fixture::Fixture::create(&path);
    for (id, text) in [
        ("ses_unicode", "Kubernetes deployment"),
        ("ses_ascii", "unrelated chatter"),
    ] {
        f.session(id, None, "Chat", "/tmp/c", "p", "m", 3_000_000, None)
            .message(id, id, "user", 100)
            .text(id, id, id, text);
    }
    drop(f);
    let ids = vec!["ses_unicode".to_string(), "ses_ascii".to_string()];
    let terms = vec!["kubernetes".to_string(), "deployment".to_string()];
    for include_tools in [false, true] {
        let matched = sessions_matching_terms(&path, &ids, &terms, 2, include_tools).unwrap();
        assert!(
            matched.contains("ses_unicode"),
            "Unicode case matches must survive the prefilter"
        );
        assert!(
            !matched.contains("ses_ascii"),
            "ASCII-only nonmatches should still be filtered"
        );
    }
}

#[test]
fn opencode_db_prefilter_preserves_escaped_unicode_tool_output() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = fixture_path(&dir);
    let f = fixture::Fixture::create(&path);
    f.session(
        "ses_tool", None, "Chat", "/tmp/c", "p", "m", 3_000_000, None,
    )
    .message("ses_tool", "msg", "assistant", 100)
    .part(
        "ses_tool",
        "msg",
        "prt",
        serde_json::json!({"type": "tool", "state": {"output": "Kubernetes"}}),
    );
    f.0.execute(
        "UPDATE part SET data = replace(data, ?1, ?2)",
        rusqlite::params!["K", r"\u212a"],
    )
    .unwrap();
    drop(f);
    let ids = vec!["ses_tool".to_string()];
    let terms = vec!["kubernetes".to_string()];
    assert!(
        sessions_matching_terms(&path, &ids, &terms, 1, true)
            .unwrap()
            .contains("ses_tool")
    );
    assert!(
        sessions_matching_terms(&path, &ids, &terms, 1, false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn opencode_stream_is_session_scoped_filters_synthetic_and_stops_early() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let f = fixture::Fixture::create(&path);
    for id in ["one", "two"] {
        f.session(
            id,
            None,
            "Conversation",
            "/tmp/sqlite",
            "p",
            "m",
            3000,
            None,
        );
        f.message(id, id, "user", 100);
    }
    f.text("one", "one", "a_text", "owned-text")
     .part("one", "one", "b_reasoning", serde_json::json!({"type":"reasoning", "text":"owned-reasoning"}))
     .part("one", "one", "c_tool", serde_json::json!({"type":"tool", "state":{"input":{"q":"owned-input"},"output":"owned-output"}}))
     .text("two", "two", "d_foreign", "foreign-text")
     .text("two", "one", "e_mismatched", "misowned-text")
     .part("one", "one", "f_synthetic", serde_json::json!({"type":"text", "text":"synthetic-text", "synthetic":true}));
    f.0.execute("INSERT INTO part (id,message_id,session_id,time_created,time_updated,data) VALUES ('g_malformed','one','one',0,0,'broken-json')", []).unwrap();
    let mut kinds = Vec::new();
    visit_search_parts(
        &path,
        "one",
        || false,
        |role, kind, json| {
            assert_eq!(role, "user");
            assert!(
                !json.contains("foreign-text")
                    && !json.contains("misowned-text")
                    && !json.contains("synthetic-text")
            );
            kinds.push(kind.to_owned());
            true
        },
    )
    .unwrap();
    assert_eq!(kinds, ["text", "reasoning", "tool"]);
    // Malformed parts are recoverable; retain the failure control with an unreadable schema.
    f.0.execute("ALTER TABLE part RENAME COLUMN id TO unreadable_id", [])
        .unwrap();
    assert!(load_preview_messages(&path, "one").is_err());
    f.0.execute("ALTER TABLE part RENAME COLUMN unreadable_id TO id", [])
        .unwrap();
    f.0.execute("DELETE FROM part WHERE id='g_malformed'", [])
        .unwrap();
    let preview = load_preview_messages(&path, "one").unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].text, "owned-text");

    let mut calls = 0;
    visit_search_parts(
        &path,
        "one",
        || false,
        |_, _, _| {
            calls += 1;
            false
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    let cancelled = std::cell::Cell::new(false);
    calls = 0;
    visit_search_parts(
        &path,
        "one",
        || cancelled.get(),
        |_, _, _| {
            calls += 1;
            cancelled.set(true);
            true
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    let absent = dir.path().join("absent.db");
    visit_search_parts(
        &absent,
        "one",
        || true,
        |_, _, _| panic!("cancelled scan visited a row"),
    )
    .unwrap();
    assert!(!absent.exists());
}

#[test]
fn opencode_db_prefilter_skips_malformed_parts_without_hiding_other_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::Fixture::create(&path);
    for (id, text) in [
        ("healthy", "needle"),
        ("mixed", "needle"),
        ("damaged", "unused"),
        ("missing", "unused"),
        ("null_text", "unused"),
        ("unrelated", "ordinary text"),
    ] {
        db.session(id, None, "Chat", "/fixture", "p", "m", 3_000_000, None)
            .message(id, id, "user", 100)
            .text(id, id, id, text);
    }
    db.text("mixed", "mixed", "mixed_bad", "unused");
    for (id, data) in [
        ("damaged", "not-json needle"),
        ("mixed_bad", "not-json needle"),
        ("missing", r#"{"type":"text"}"#),
        ("null_text", r#"{"type":"text","text":null}"#),
    ] {
        db.0.execute("UPDATE part SET data = ?1 WHERE id = ?2", [data, id])
            .unwrap();
    }
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let ids = [
        "healthy",
        "mixed",
        "damaged",
        "missing",
        "null_text",
        "unrelated",
    ]
    .map(str::to_string);
    for include_tools in [false, true] {
        let matched = sessions_matching_terms(&path, &ids, &["needle".into()], 1, include_tools)
            .expect("damaged JSON must not discard the rest of the batch");
        assert_eq!(
            matched,
            std::collections::HashSet::from(["healthy".to_string(), "mixed".to_string()])
        );
        for id in matched {
            let messages = load_search_messages(&path, &id, include_tools)
                .expect("a malformed neighboring part must not hide valid messages");
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].text, "needle");
        }
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn opencode_db_prefilter_keeps_decoded_json_escapes_for_tool_search() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::Fixture::create(&path);
    db.session("one", None, "Chat", "/fixture", "p", "m", 3_000_000, None)
        .message("one", "one", "assistant", 100)
        .part(
            "one",
            "one",
            "one",
            serde_json::json!({
                "type":"tool", "state":{"output":"C:\\repo\nnext\t\"quoted\""}
            }),
        );
    drop(db);
    let messages = load_search_messages(&path, "one", true).unwrap();
    for term in [r"C:\repo", "repo\nnext", "next\t\"quoted\""] {
        assert!(messages[0].text.contains(term));
        assert!(
            sessions_matching_terms(&path, &["one".into()], &[term.into()], 1, true)
                .unwrap()
                .contains("one")
        );
    }
}
