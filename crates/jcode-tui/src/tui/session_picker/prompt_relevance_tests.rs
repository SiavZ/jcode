// Purpose: Compare prompt phrases and repetition with competing metadata, tool output and distant misspellings.
// Invariants: Prefer local user intent and cap repetition evidence without counting generated text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn retyped_wake_prompt_beats_incidental_literal_transcript_hits() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.json");
    // A huge unrelated session can contain every query word, but not together.
    std::fs::write(&path, r#"{"text":"do unrelated we unrelated have unrelated logs unrelated of unrelated how unrelated long unrelated it unrelated takes unrelated to unrelated conenct unrelated internet unrelated after unrelated wake"}"#).unwrap();
    let mut target = session(
        "wake",
        "Network resume timing",
        100,
        &temp.path().join("absent.json"),
    );
    target.first_user_prompt = Some("do we have logs of how long it takes to connect to internet after wake from msleep? happened just now and seemed fast".into());
    let unrelated = session("cache", "Cache miss investigation", 0, &path);
    let mut picker = SessionPicker::new(vec![unrelated, target]);
    for query in [
        "do we have logs of how long",
        "do we have logs ofhow long",
        "do we have logs of how long it takes to conenct to internet after wake",
        "do we have logs of how long it takes to connect to internet after wake from msleep?",
    ] {
        picker.search_query = query.into();
        picker.rebuild_items();
        wait(&mut picker);
        assert_eq!(
            ids(&picker).first().map(String::as_str),
            Some("wake"),
            "{query}"
        );
    }
}

#[test]
fn opening_prompt_evidence_requires_a_local_multiword_match() {
    assert_eq!(
        opening_prompt_rank(
            "do something we something have something logs",
            "do we have logs"
        ),
        0
    );
    assert_eq!(opening_prompt_rank("logs about wake", "wake logs"), 2);
    assert_eq!(opening_prompt_rank("logs about wake", "logs logs"), 0);
    assert_eq!(
        opening_prompt_rank(
            "unrelated discussion about caches",
            "do we have logs of how long"
        ),
        0
    );
    assert!(
        opening_prompt_rank(
            "DO we have logs of how long?",
            "do we have logs of how long"
        ) > 0
    );
}

#[test]
fn mxabox_literal_transcript_hit_beats_recent_fuzzy_metadata_and_transcripts() {
    let temp = tempfile::tempdir().unwrap();
    let literal = temp.path().join("literal.json");
    let fuzzy = temp.path().join("fuzzy.json");
    std::fs::write(&literal, r#"{"text":"repair mxabox integration"}"#).unwrap();
    std::fs::write(&fuzzy, r#"{"text":"repair maxbox integration"}"#).unwrap();
    let mut picker = SessionPicker::new(vec![
        session("metadata", "maxbox", 0, &fuzzy),
        session("transcript", "unrelated", 1, &fuzzy),
        session("literal", "old integration work", 1000, &literal),
    ]);
    picker.search_query = "mxabox".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker).first().map(String::as_str), Some("literal"));
}

#[test]
fn fuzzy_transcript_search_rejects_distant_spellings_regardless_of_recency() {
    let temp = tempfile::tempdir().unwrap();
    let close = temp.path().join("close.json");
    let loose = temp.path().join("loose.json");
    std::fs::write(&close, r#"{"text":"maxbox"}"#).unwrap();
    std::fs::write(&loose, r#"{"text":"maxboxes"}"#).unwrap();
    let tokens = search_query_tokens("mxabox");
    let cancel = AtomicBool::new(false);
    let close_score = paths_match_scored(std::slice::from_ref(&close), &tokens, &cancel).unwrap();
    assert!(close_score > 0);
    assert!(paths_match_scored(std::slice::from_ref(&loose), &tokens, &cancel).is_none());
    let mut picker = SessionPicker::new(vec![
        session("loose", "unrelated", 0, &loose),
        session("close", "unrelated", 1000, &close),
    ]);
    picker.search_query = "mxabox".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["close"]);
}

#[test]
fn fork_basten_does_not_find_an_incidental_tuning_fork_essay() {
    let temp = tempfile::tempdir().unwrap();
    let essay = temp.path().join("essay.json");
    let target = temp.path().join("target.json");
    std::fs::write(&essay, r#"{"messages":[{"role":"user","content":"Write a 4000 word essay on the history of timekeeping. Use no tools."},{"role":"assistant","content":"The tuning fork vibrates. A clock based on atoms. Laser cooling slowed atoms almost to a standstill. The basement laboratory kept time."}]}"#).unwrap();
    std::fs::write(
        &target,
        r#"{"messages":[{"role":"user","content":"fork basten and fix the integration"}]}"#,
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let tokens = search_query_tokens("fork basten");
    let mut scores = WordScores::default();
    let mut streaming = Scan::new(&tokens, &[], &cancel, ScanMode::Fuzzy, &mut scores);
    scan_file_streaming(&essay, &mut streaming);
    assert!(streaming.evidence().is_none());
    scan_file_streaming(&target, &mut streaming);
    assert!(streaming.evidence().is_some());
    let mut picker = SessionPicker::new(vec![
        session(
            "essay",
            "Write a 4000 word essay on the history of timekeeping",
            0,
            &essay,
        ),
        session("target", "Integration", 1000, &target),
    ]);
    picker.search_query = "fork basten".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["target"]);
    // Repeat against resident token and decoded-text caches as well.
    picker.search_query = "fork bastem".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["target"]);
}

#[test]
fn later_prompt_beats_exact_summary_chatter_and_incidental_paths() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target.json");
    let noise = temp.path().join("noise.json");
    std::fs::write(&target, r#"{"messages":[{"role":"user","content":"Check the release"},{"role":"assistant","content":"Review the launch video subtitles"},{"role":"user","content":"Can you fix the launch video subtitles before publishing?"}]}"#).unwrap();
    std::fs::write(&noise, r#"{"messages":[{"role":"assistant","content":"fix the launch video subtitles"},{"role":"tool","content":"fix the launch video subtitles"}]}"#).unwrap();
    for query in [
        "subtitles",
        "video subtitles",
        "fix launch video subtitles",
        "fix the launch video subtitles",
    ] {
        let mut prompt = session("prompt", "Release review", 86400, &target);
        prompt.first_user_prompt = Some("Check the release".into());
        let mut summary = session("summary", query, 1, &noise);
        summary.user_intention = Some(query.into());
        let mut incidental = session("incidental", "cleanup", 0, &noise);
        incidental.working_dir = Some("/work/fix-the-launch-video-subtitles".into());
        let mut picker = SessionPicker::new(vec![incidental, summary, prompt]);
        picker.search_query = query.into();
        picker.rebuild_items();
        wait(&mut picker);
        assert_eq!(ids(&picker).len(), 3, "{query}");
        assert_eq!(ids(&picker)[0], "prompt", "{query}");
    }
}

#[test]
fn exact_session_name_still_beats_a_user_mention() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("absent.json");
    let named = session("otter", "Infrastructure", 500, &path);
    let mut mention = session("other", "Find otter", 0, &path);
    mention.first_user_prompt = Some("find otter".into());
    let mut picker = SessionPicker::new(vec![mention, named]);
    picker.search_query = "otter".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["otter", "other"]);
}

#[test]
fn user_prompt_transcript_hit_beats_recent_tool_output_hit() {
    let temp = tempfile::tempdir().unwrap();
    let user_path = temp.path().join("user.jsonl");
    let tool_path = temp.path().join("tool.jsonl");
    std::fs::write(
        &user_path,
        concat!(
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"please fix zanzibar parsing"}]}}"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        &tool_path,
        concat!(
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"grep found zanzibar parsing"}}"#,
            "\n"
        ),
    )
    .unwrap();
    let tool = session("tool", "unrelated", 0, &tool_path);
    let user = session("user", "unrelated", 500, &user_path);
    let mut picker = SessionPicker::new(vec![tool, user]);
    picker.search_query = "zanzibar parsing".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["user", "tool"]);
}

#[test]
fn repeated_rendering_requests_outrank_recent_rendering_bug_title() {
    use super::super::source::{Source, push_mark};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("absent.json");
    let mut bug = session("bug", "Desktop rendering bug", 0, &path);
    push_mark(&mut bug.search_index, Source::User);
    bug.search_index.push_str("fix this rendering bug");
    push_mark(&mut bug.search_index, Source::ToolOutput);
    bug.search_index.push_str(&" render".repeat(500));
    let mut video = session("video", "Jcode v1 announcement", 3600, &path);
    video.parent_id = Some("announcement".into());
    video.first_user_prompt = Some("make faithful renders for a launch video".into());
    push_mark(&mut video.search_index, Source::User);
    video.search_index.push_str(
        "make faithful renders for a launch video. wire in headless rendering. \
         you should implement direct rendering code",
    );
    let mut picker = SessionPicker::new(vec![bug, video]);
    // This fork hides spawned sessions (those with a parent) by default.
    picker.show_spawned_sessions = true;
    picker.search_query = "render".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["video", "bug"]);
}

#[test]
fn user_mention_frequency_is_bounded_and_ignores_generated_text() {
    use super::super::source::{Source, push_mark, user_mentions};
    let tokens = search_query_tokens("render video");
    let mut index = "render video ".repeat(100);
    assert_eq!(user_mentions(&index, &tokens), 0);
    push_mark(&mut index, Source::User);
    index.push_str("render render video");
    push_mark(&mut index, Source::Assistant);
    index.push_str(&"render video ".repeat(100));
    assert_eq!(user_mentions(&index, &tokens), 3);
    push_mark(&mut index, Source::User);
    index.push_str(&"render video ".repeat(100));
    assert_eq!(user_mentions(&index, &tokens), 8);
}

#[test]
fn retyped_later_user_prompt_beats_scattered_literal_hits() {
    let temp = tempfile::tempdir().unwrap();
    let target_path = temp.path().join("target.jsonl");
    let noise_path = temp.path().join("noise.jsonl");
    let user = |text: &str| {
        format!(
            "{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{text}\"}}]}}}}\n"
        )
    };
    std::fs::write(
        &target_path,
        user("can you tell me about resume session search") + &user("okay ltes do that"),
    )
    .unwrap();
    // Every query word appears literally, but never together.
    std::fs::write(
        &noise_path,
        user("okay great") + &user("oaky is a typo") + &user("ltes test") + &user("do that later"),
    )
    .unwrap();
    for query in [
        "oaky ltes do that",
        "okay ltes do that",
        "that okay",
        "that okay ltes",
    ] {
        let target = session("target", "resume search", 500, &target_path);
        let noise = session("noise", "unrelated", 0, &noise_path);
        let mut picker = SessionPicker::new(vec![noise, target]);
        picker.search_query = query.into();
        picker.rebuild_items();
        wait(&mut picker);
        assert_eq!(
            ids(&picker).first().map(String::as_str),
            Some("target"),
            "{query}"
        );
    }
}

#[test]
fn typo_in_user_prompt_beats_literal_words_scattered_in_tool_output() {
    let temp = tempfile::tempdir().unwrap();
    let user = |text: &str| {
        format!(
            "{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{text}\"}}]}}}}\n"
        )
    };
    let tool = |text: &str| {
        format!(
            "{{\"type\":\"response_item\",\"payload\":{{\"type\":\"function_call_output\",\"call_id\":\"c\",\"output\":\"{text}\"}}}}\n"
        )
    };
    let mut sessions = Vec::new();
    // Every word appears literally, but "zanzibar" only in a tool dump.
    for index in 0..8 {
        let path = temp.path().join(format!("common{index}.jsonl"));
        std::fs::write(&path, user("build the app") + &tool("zanzibar")).unwrap();
        sessions.push(session(
            &format!("common{index}"),
            "unrelated",
            index,
            &path,
        ));
    }
    // The user typed the distinctive word, with a typo in a common one.
    let path = temp.path().join("rare.jsonl");
    std::fs::write(&path, user("biuld the zanzibar parser")).unwrap();
    sessions.push(session("rare", "unrelated", 500, &path));
    let mut picker = SessionPicker::new(sessions);
    picker.search_query = "build the zanzibar".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker).first().map(String::as_str), Some("rare"));
}

#[test]
fn todo_plan_user_intention_phrase_outranks_scattered_user_prompts() {
    use super::super::source::{Source, push_mark};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("absent.json");

    let mut scattered = session("ship-v1", "Ship jcode v1", 5 * 86_400, &path);
    push_mark(&mut scattered.search_index, Source::User);
    scattered.search_index.push_str(
        "release jcode v1 now. please fix the build. check all tests. what is remaining?",
    );

    let mut intent_match = session(
        "release-bugs",
        "Fix All Release/Discord Pipeline Bugs & Refresh Messages",
        45 * 60,
        &path,
    );
    intent_match.first_user_prompt =
        Some("Make interactive, logical commits for the current uncommitted work.".into());
    intent_match.user_intention =
        Some("Fix all remaining release-notes and Discord pipeline bugs found in the audit".into());
    intent_match
        .search_index
        .push_str(" fix all remaining release-notes and discord pipeline bugs found in the audit");

    let mut picker = SessionPicker::new(vec![scattered, intent_match]);
    picker.search_query = "fix all remaining release".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["release-bugs", "ship-v1"]);
}

#[test]
fn mid_word_prefix_phrase_keeps_intent_match_ranked_first() {
    use super::super::source::{Source, push_mark};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("absent.json");

    let mut scattered = session("scattered", "Ship jcode v1", 10, &path);
    push_mark(&mut scattered.search_index, Source::User);
    scattered
        .search_index
        .push_str("fix one thing, check all logs, release later");

    let mut intent_match = session("intent-hit", "Pipeline work", 500, &path);
    intent_match.user_intention = Some("Fix all release bugs".into());
    intent_match.search_index.push_str(" fix all release bugs");

    let mut picker = SessionPicker::new(vec![scattered, intent_match]);
    picker.search_query = "fix all rel".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["intent-hit", "scattered"]);
}

#[test]
fn single_word_intent_match_outranks_chatty_incidental_session() {
    use super::super::source::{Source, push_mark};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("absent.json");

    let mut chatty = session("chatty", "General cleanup", 0, &path);
    push_mark(&mut chatty.search_index, Source::User);
    chatty
        .search_index
        .push_str("discord discord discord discord discord");

    let mut focused = session("focused", "Discord pipeline", 3600, &path);
    focused.user_intention = Some("Fix Discord webhook delivery".into());
    push_mark(&mut focused.search_index, Source::User);
    focused.search_index.push_str("fix discord webhook");

    let mut picker = SessionPicker::new(vec![chatty, focused]);
    picker.search_query = "discord".into();
    picker.rebuild_items();
    wait(&mut picker);
    assert_eq!(ids(&picker), ["focused", "chatty"]);
}
