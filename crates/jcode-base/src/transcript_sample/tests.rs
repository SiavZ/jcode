// Purpose: Replay temporary transcripts from each supported harness and compare selection and tool pairing.
// Invariants: Skip injected context, debug and child sessions and rank by conversation length before clipping.
// Outbound module/file tree:
// crates/jcode-base/src/transcript_sample/tests.rs
// ├── crates/jcode-base/src/transcript_sample.rs
// ├── crates/jcode-base/src/transcript_sample/turns.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn write(path: &Path, lines: &[serde_json::Value]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    std::fs::write(path, body.join("\n")).unwrap();
}

fn codex_line(payload: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "type": "response_item", "payload": payload })
}

#[test]
fn codex_rollout_pairs_tool_output_and_skips_injected_context() {
    let home = tempfile::tempdir().unwrap();
    let mut lines = vec![serde_json::json!({"type":"session_meta","payload":{"id":"x"}})];
    lines.push(codex_line(serde_json::json!({"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]})));
    for n in 0..4 {
        lines.push(codex_line(serde_json::json!({"type":"message","role":"user","content":[{"type":"input_text","text":format!("fix bug {n}")}]})));
        lines.push(codex_line(serde_json::json!({"type":"custom_tool_call","call_id":format!("c{n}"),"name":"exec","input":"ls -la"})));
        lines.push(codex_line(serde_json::json!({"type":"custom_tool_call_output","call_id":format!("c{n}"),"output":[{"type":"input_text","text":"README.md"}]})));
        lines.push(codex_line(serde_json::json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done."}]})));
    }
    write(
        &home.path().join(".codex/sessions/2026/09/20/rollout.jsonl"),
        &lines,
    );
    let sample = recent_external_transcript_in(home.path()).expect("sample");
    assert_eq!(sample.source, "Codex");
    assert_eq!(sample.turns[0], SampleTurn::User("fix bug 0".into()));
    assert_eq!(
        sample.turns[1],
        SampleTurn::Tool {
            name: "bash".into(),
            input: r#"{"command":"ls -la"}"#.into(),
            output: "README.md".into()
        }
    );
    assert_eq!(sample.turns.len(), 12);
}

#[test]
fn codex_exec_scripts_unwrap_to_their_command() {
    let raw = r#"const r = await tools.exec_command({"cmd":"sed -n '1,9p' a.md","yield_time_ms":10}); text(r.output);"#;
    assert_eq!(codex_tool_input(raw), r#"{"command":"sed -n '1,9p' a.md"}"#);
    assert_eq!(codex_tool_input(r#"{"path":"a"}"#), r#"{"path":"a"}"#);
}

#[test]
fn short_or_missing_histories_yield_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert!(recent_external_transcript_in(home.path()).is_none());
    write(
        &home.path().join(".codex/sessions/a.jsonl"),
        &[codex_line(
            serde_json::json!({"type":"message","role":"user","content":"hi"}),
        )],
    );
    assert!(recent_external_transcript_in(home.path()).is_none());
}

#[test]
fn claude_transcript_attaches_tool_results_to_their_calls() {
    let home = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    let mut parent: Option<String> = None;
    let mut entry = |kind: &str, content: serde_json::Value| {
        let uuid = format!("u{}", lines.len());
        lines.push(serde_json::json!({
            "type": kind, "uuid": uuid, "parentUuid": parent, "sessionId": "s",
            "message": {"role": kind, "content": content}
        }));
        parent = Some(uuid);
    };
    for n in 0..3 {
        entry("user", serde_json::json!(format!("task {n}")));
        entry(
            "assistant",
            serde_json::json!([
                {"type":"thinking","thinking":"plan it","signature":"x"},
                {"type":"tool_use","id":format!("t{n}"),"name":"Read","input":{"file_path":"a.rs"}}
            ]),
        );
        entry(
            "user",
            serde_json::json!([{"type":"tool_result","tool_use_id":format!("t{n}"),"content":"fn main() {}"}]),
        );
        entry(
            "assistant",
            serde_json::json!([{"type":"text","text":"Looks good."}]),
        );
    }
    write(&home.path().join(".claude/projects/p/s.jsonl"), &lines);
    let sample = recent_external_transcript_in(home.path()).expect("sample");
    assert_eq!(sample.source, "Claude Code");
    assert_eq!(sample.turns[1], SampleTurn::Reasoning("plan it".into()));
    assert!(
        matches!(&sample.turns[2], SampleTurn::Tool { output, .. } if output == "fn main() {}")
    );
    assert_eq!(sample.turns.len(), 12);
}

fn jcode_session(dir: &Path, name: &str, prompts: usize, extra: serde_json::Value) {
    let mut messages = vec![serde_json::json!({
        "role": "user", "display_role": "system",
        "content": [{"type": "text", "text": "Session Context"}]
    })];
    for n in 0..prompts {
        messages.push(serde_json::json!({"role":"user","content":[{"type":"text","text":format!("jcode task {n}")}]}));
        messages.push(serde_json::json!({"role":"assistant","content":[
            {"type":"reasoning_trace","text":"think"},
            {"type":"tool_use","id":format!("j{n}"),"name":"read","input":{"file_path":"a.rs","limit":null}}
        ]}));
        messages.push(serde_json::json!({"role":"user","content":[{"type":"tool_result","tool_use_id":format!("j{n}"),"content":"ok"}]}));
        messages.push(
            serde_json::json!({"role":"assistant","content":[{"type":"text","text":"done"}]}),
        );
    }
    let mut session = serde_json::json!({"id": name, "parent_id": null, "messages": messages});
    for (key, value) in extra.as_object().unwrap() {
        session[key] = value.clone();
    }
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(format!("{name}.json")), session.to_string()).unwrap();
}

#[test]
fn reasoning_stored_after_text_replays_before_it() {
    let mut parsed = Parsed::new();
    let mut pending = Pending::default();
    let content = serde_json::json!([
        {"type":"text","text":"answer"},
        {"type":"reasoning_trace","text":"thought"},
        {"type":"tool_use","id":"t","name":"read","input":{}},
        {"type":"text","text":"after"},
        {"type":"thinking","thinking":"late"}
    ]);
    anthropic_blocks(&mut parsed, &mut pending, false, Some(&content));
    let kinds: Vec<_> = parsed
        .turns
        .iter()
        .map(|turn| match turn {
            SampleTurn::Reasoning(text) | SampleTurn::Assistant(text) => text.as_str(),
            SampleTurn::Tool { .. } => "tool",
            SampleTurn::User(_) => "user",
        })
        .collect();
    assert_eq!(kinds, ["thought", "answer", "tool", "late", "after"]);
}

#[test]
fn jcode_sessions_replay_and_skip_debug_children_and_context() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".jcode/sessions");
    jcode_session(&dir, "session_a", 3, serde_json::json!({}));
    // Longer, but debug and subagent sessions never replay.
    jcode_session(
        &dir,
        "session_debug",
        20,
        serde_json::json!({"is_debug": true}),
    );
    jcode_session(
        &dir,
        "session_child",
        20,
        serde_json::json!({"parent_id": "session_a"}),
    );
    std::fs::write(dir.join("notes.json"), "{}").unwrap();
    let sample = recent_external_transcript_in(home.path()).expect("sample");
    assert_eq!(sample.source, "Jcode");
    assert_eq!(sample.turns[0], SampleTurn::User("jcode task 0".into()));
    assert_eq!(sample.turns[1], SampleTurn::Reasoning("think".into()));
    assert_eq!(
        sample.turns[2],
        SampleTurn::Tool {
            name: "read".into(),
            input: r#"{"file_path":"a.rs"}"#.into(),
            output: "ok".into()
        }
    );
    assert_eq!(sample.turns.len(), 12);
}

#[test]
fn the_longest_session_wins_over_the_newest_across_harnesses() {
    let home = tempfile::tempdir().unwrap();
    jcode_session(
        &home.path().join(".jcode/sessions"),
        "session_long",
        30,
        serde_json::json!({}),
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
    // Newer, but short.
    let mut lines = Vec::new();
    for n in 0..3 {
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"user","content":format!("codex {n}")}),
        ));
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"assistant","content":"ok"}),
        ));
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"assistant","content":"more"}),
        ));
    }
    write(&home.path().join(".codex/sessions/new.jsonl"), &lines);
    let sample = recent_external_transcript_in(home.path()).expect("sample");
    assert_eq!(sample.source, "Jcode");
    // The replay is capped, the ranking is not.
    assert_eq!(sample.turns.len(), MAX_TURNS);
}

#[test]
fn showcase_spans_harnesses_before_repeating_one() {
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".jcode/sessions");
    jcode_session(&sessions, "session_long", 30, serde_json::json!({}));
    jcode_session(&sessions, "session_mid", 20, serde_json::json!({}));
    let mut lines = Vec::new();
    for n in 0..4 {
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"user","content":format!("codex {n}")}),
        ));
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"assistant","content":"ok"}),
        ));
        lines.push(codex_line(
            serde_json::json!({"type":"message","role":"assistant","content":"more"}),
        ));
    }
    write(&home.path().join(".codex/sessions/short.jsonl"), &lines);

    let sources = |limit| {
        recent_external_transcripts_in(home.path(), limit)
            .into_iter()
            .map(|sample| sample.source)
            .collect::<Vec<_>>()
    };
    // The longest leads, a shorter Codex session beats a second Jcode one.
    assert_eq!(sources(3), ["Jcode", "Codex", "Jcode"]);
    assert_eq!(sources(2), ["Jcode", "Codex"]);
    assert!(sources(0).is_empty());
    assert_eq!(
        recent_external_transcript_in(home.path()).map(|sample| sample.source),
        Some("Jcode")
    );
}

#[test]
fn a_single_prompt_tool_storm_is_not_a_conversation() {
    let home = tempfile::tempdir().unwrap();
    let mut lines = vec![codex_line(
        serde_json::json!({"type":"message","role":"user","content":"go"}),
    )];
    for n in 0..20 {
        lines.push(codex_line(serde_json::json!({"type":"function_call","call_id":format!("c{n}"),"name":"shell","arguments":"{}"})));
    }
    write(&home.path().join(".codex/sessions/storm.jsonl"), &lines);
    assert!(recent_external_transcript_in(home.path()).is_none());
}

#[test]
fn pi_and_cursor_sessions_replay() {
    let home = tempfile::tempdir().unwrap();
    let mut pi = vec![serde_json::json!({"type":"session","id":"p","cwd":"/x"})];
    for n in 0..3 {
        pi.push(serde_json::json!({"type":"message","message":{"role":"user","content":[{"type":"text","text":format!("pi {n}")}]}}));
        pi.push(
            serde_json::json!({"type":"message","message":{"role":"assistant","content":[
                {"type":"thinking","thinking":"hm"},
                {"type":"toolCall","id":format!("p{n}"),"name":"bash","arguments":{"command":"ls"}}
            ]}}),
        );
        pi.push(serde_json::json!({"type":"message","message":{"role":"toolResult","toolCallId":format!("p{n}"),"content":[{"type":"text","text":"a.rs"}]}}));
        pi.push(serde_json::json!({"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}}));
    }
    write(&home.path().join(".pi/agent/sessions/x/s.jsonl"), &pi);
    let sample = recent_external_transcript_in(home.path()).expect("pi sample");
    assert_eq!(sample.source, "Pi");
    assert_eq!(
        sample.turns[2],
        SampleTurn::Tool {
            name: "bash".into(),
            input: r#"{"command":"ls"}"#.into(),
            output: "a.rs".into()
        }
    );

    let home = tempfile::tempdir().unwrap();
    let mut cursor = Vec::new();
    for n in 0..5 {
        cursor.push(serde_json::json!({"role":"user","message":{"content":[{"type":"text","text":format!("cursor {n}")}]}}));
        cursor.push(serde_json::json!({"role":"assistant","message":{"content":[{"type":"text","text":"sure"}]}}));
    }
    let root = home.path().join(".cursor/projects/p/agent-transcripts/s");
    write(&root.join("s.jsonl"), &cursor);
    // Subagent runs are not whole sessions, even when longer.
    let mut sub = cursor.clone();
    sub.extend(cursor.clone());
    write(&root.join("subagents/c.jsonl"), &sub);
    let sample = recent_external_transcript_in(home.path()).expect("cursor sample");
    assert_eq!(sample.source, "Cursor");
    assert_eq!(sample.turns.len(), 10);
}
