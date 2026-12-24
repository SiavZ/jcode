// Purpose: Test how a replay splits legacy worker checkpoints and hides machine context.
// Invariants: Ordinary text that only looks like a worker record is not split.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/transcript/attempts/tests/worker_checkpoints.rs
// ├── crates/jcode-serverless-tui/src/transcript/attempts.rs
// ├── crates/jcode-serverless-tui/src/transcript/attempts/tests.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

const WORKER: &str = "sess_36d9194d-afa5-418a-be7d-37527c27aa59";
const CONTEXT: &str = "<system-reminder>\n# Session Context\nDate: 2026-12-19\nTime: 00:59:00\nTimezone: +00:00\nOS: windows\nArchitecture: x86_64\nJcode version: v1.10.0\nHardware: private\n</system-reminder>";

fn errors_in(file: &Value) -> Vec<&Value> {
    file["replay_events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["role"] == "error")
        .collect()
}

#[test]
fn clipped_extraction_previews_are_not_replayed_as_user_commands() {
    let prefix = "**User:** <system-reminder> # Session Context Date: 2026-12-19 Time: 00:59…";
    assert!(is_auxiliary_preview(WORKER, prefix));
    assert!(is_auxiliary_preview(
        WORKER,
        &prefix.replace("Date:", "Self-development mode: desktop Date:")
    ));
    assert!(!is_auxiliary_preview("session_real", prefix));
    assert!(!is_auxiliary_preview("sess_not-an-id", prefix));
    assert!(!is_auxiliary_preview(WORKER, "**User:** ordinary markdown"));
    let source = ReplaySource::new("t".into(), WORKER.into());
    let mut snap = snapshot();
    snap.session_usage[0].session_id = WORKER.into();
    snap.session_usage[0].last_prompt = Some(prefix.into());
    for item in &mut snap.onboarding[0].events {
        item.session_id = Some(WORKER.into());
        if item.kind == "submitted" {
            item.detail = format!("openai · {prefix}");
        }
    }
    let file = source
        .to_session(&json!({}), "test", &source.info(Some(&snap)))
        .unwrap();
    assert_eq!(file["replay_facts"]["background"], true);
    assert!(file["replay_facts"].get("startup").is_none());
    assert_eq!(file["messages"], json!([]));
    assert_eq!(errors_in(&file).len(), 2);
    assert!(!file.to_string().contains("Session Context"));

    let mut snap = snapshot();
    snap.onboarding.clear();
    snap.session_usage[0].last_prompt = Some(prefix.strip_prefix("**User:** ").unwrap().into());
    let file = replay(json!({"relay_history":[user(CONTEXT)]}), vec![], &snap);
    assert_eq!(file["messages"], json!([]));
    assert_eq!(errors_in(&file).len(), 1);
    assert!(!file.to_string().contains("Session Context"));
}

#[test]
fn legacy_worker_checkpoint_recovers_each_input_without_replaying_the_machine_preview() {
    let prompt = "fix iphone not connecting to pc";
    let raw = format!("**User:**\n{CONTEXT}\n\n**User:**\n{prompt}\n\n**User:**\n{prompt}\n\n");
    let preview = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut snap = snapshot();
    snap.session_usage[0].session_id = WORKER.into();
    snap.session_usage[0].last_prompt = Some(preview[..160].into());
    snap.session_usage[0].prompt_count = Some(1);
    let mut events = vec![
        event(11, "submitted", &format!("openai · {}…", &preview[..159])),
        event(12, "failed", "409 Conflict: cooling down"),
    ];
    for event in &mut events {
        event.session_id = Some(WORKER.into());
    }
    snap.onboarding[0].events = events;
    let mut source = ReplaySource::new("t".into(), WORKER.into());
    source.turns = vec![turn(12, "409 Conflict", "cooling down")];
    let mut request = user(&raw);
    request["timestamp"] = json!("2026-12-19T00:59:00Z");
    let saved = json!({"turns":[], "in_flight":false, "relay_history":[request]});
    let file = source
        .to_session(&saved, "test", &source.info(Some(&snap)))
        .unwrap();
    assert_eq!(file["replay_facts"]["background"], true);
    let messages = file["messages"].as_array().unwrap();
    assert_eq!(
        messages.iter().filter_map(input).collect::<Vec<_>>(),
        [prompt, prompt]
    );
    assert_eq!(messages[0]["timestamp"], request["timestamp"]);
    let errors = errors_in(&file);
    assert_eq!(errors.len(), 1);
    assert!(stamp(&messages[0]).unwrap() < stamp(errors[0]).unwrap());
    for internal in [
        "**User:**",
        "system-reminder",
        "# Session Context",
        "Hardware: private",
    ] {
        assert!(!file.to_string().contains(internal));
    }
    assert_eq!(saved["relay_history"][0], request);

    // The worker submitted one request. Replies in its captured chat do not
    // complete gateway turns or move the onboarding error before the chat.
    for suffix in [
        "",
        "\n\n**User:**\nfirst\n\n**Assistant:**\nanswered\n\n**User:**\nnext",
    ] {
        let raw = format!("**User:**\n{CONTEXT}{suffix}\n\n");
        let file = source
            .to_session(
                &json!({"relay_history":[user(&raw)]}),
                "test",
                &source.info(Some(&snap)),
            )
            .unwrap();
        assert_eq!(
            file["messages"].as_array().unwrap().len(),
            if suffix.is_empty() { 0 } else { 3 }
        );
        let errors = errors_in(&file);
        assert_eq!(errors.len(), 1);
        assert_eq!(file["updated_at"], errors[0]["timestamp"]);
    }
}

#[test]
fn ordinary_markdown_and_unverified_worker_lookalikes_are_not_split() {
    let wrapped = format!("**User:**\n{CONTEXT}\n\n**User:**\nordinary text");
    for (session, text) in [
        ("session_normal", wrapped.as_str()),
        (WORKER, "**User:**\nexample\n\n**Assistant:**\nnot a reply"),
        (
            WORKER,
            "**User:**\n<system-reminder>\n# Session Context\nDate: today\n\n**User:**\nexample",
        ),
        (
            WORKER,
            "**User:**\n<system-reminder>\nOther notice\n</system-reminder>\n\n**User:**\nexample",
        ),
        (
            WORKER,
            "# Session Context\nOS: windows\n\n**User:**\nexample",
        ),
    ] {
        let raw = user(text);
        let restored = history::for_replay(&json!({"relay_history":[raw]}), session);
        assert_eq!(restored.messages, [raw]);
    }
    let quoted = user(&wrapped);
    let ordinary =
        json!({"context":{"history":[quoted],"system":"Review this Markdown for errors."}});
    assert_eq!(
        history::for_replay(&ordinary, WORKER).messages,
        std::slice::from_ref(&quoted)
    );
    let conversation = vec![user("start"), answer("ok"), quoted];
    let restored = history::for_replay(&json!({"context":{"history":conversation}}), WORKER);
    assert_eq!(restored.messages, conversation);
}

#[test]
fn worker_preserves_fenced_role_examples_and_unpaired_result_text() {
    let example = "```markdown\n\n**User:**\nexample\n\n**Assistant:**\nanswer\n```";
    let prompt =
        format!("**User:**\n{CONTEXT}\n\n**User:**\n{example}\n\n**User:**\n[Result: first]");
    let saved = json!({"relay_history":[user(&prompt)]});
    assert_eq!(
        history::for_replay(&saved, WORKER).messages,
        [user(example), user("[Result: first]")]
    );
}

#[test]
fn worker_tool_summaries_remain_text_and_real_system_wakes_keep_their_role() {
    let raw = format!(
        "**User:**\n{CONTEXT}\n\n**User:**\n  first\n  continuation\n\n**Assistant:**\n[Used tool: bash]\n\n**User:**\n[Result: {{\"type\":\"tool_use\"}}]\n\n**Assistant:**\ndone\n\n**User:**\n<system-reminder>\nReview elapsed runtime.\n</system-reminder>\n\n**User:**\nnext"
    );
    for saved in [
        json!({"context":{"history":[user(&raw)]}}),
        json!({"turns":[{"prompt":raw, "response":"internal extraction output"}]}),
        json!({"relay_history":[user(&raw)], "live_progress":{"seq":1,
            "events":[{"kind":"text", "text":"internal extraction output"}]}}),
    ] {
        let file = ReplaySource::new("t".into(), WORKER.into())
            .to_session(&saved, "test", &SessionInfo::default())
            .unwrap();
        let messages = file["messages"].as_array().unwrap();
        assert_eq!(file["replay_facts"]["background"], true);
        assert!(file["replay_facts"]["live_progress"].is_null());
        assert_eq!(
            messages.iter().filter_map(input).collect::<Vec<_>>(),
            ["  first\n  continuation", "next"]
        );
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"][0]["text"], "[Used tool: bash]");
        assert_eq!(messages[2]["content"][0]["text"], "done");
        assert!(messages.iter().all(|m| m["content"][0]["type"] == "text"));
        assert_eq!(file["replay_events"][0]["role"], "system");
        assert_eq!(
            file["replay_events"][1]["content"],
            "Review elapsed runtime."
        );
        assert!(!file.to_string().contains("internal extraction output"));
    }
}

#[test]
fn structured_machine_block_does_not_swallow_real_text_media_or_later_notices() {
    let request = json!({"role":"user", "content":[
        {"type":"text", "text":CONTEXT},
        {"type":"image", "media_type":"image/png", "data":"image-data"},
        {"type":"text", "text":"show me **User:** in markdown"}
    ]});
    let wake = user("<system-reminder>Review elapsed runtime.</system-reminder>");
    let saved = json!({"context":{"history":[request, answer("ok"), wake]}});
    let file = ReplaySource::new("t".into(), "session_regular".into())
        .to_session(&saved, "test", &SessionInfo::default())
        .unwrap();
    assert_eq!(file["messages"][0]["content"][0]["type"], "image");
    assert_eq!(
        input(&file["messages"][0]).unwrap(),
        "show me **User:** in markdown"
    );
    assert_eq!(
        file["replay_events"][0]["content"],
        "Review elapsed runtime."
    );
    assert!(!file.to_string().contains("Hardware: private"));
}
