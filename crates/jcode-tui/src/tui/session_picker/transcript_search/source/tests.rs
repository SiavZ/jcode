// Purpose: Verify native and external origin tags, marker boundaries, source weighting and sampling under tool floods.
// Invariants: Keep user prompts stronger than tool output and distinguish projects from session identifiers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/source/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── external: serde [test]
// └── external: serde_json [test]
use super::*;
use serde::de::DeserializeSeed;

#[derive(Default)]
struct Collect(Vec<(String, Source)>);
impl Sink for Collect {
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str> {
        self.0.push((text.to_owned(), source));
        Ok(())
    }
}

fn classify(json: &str) -> Vec<(String, Source)> {
    let mut sink = Collect::default();
    Walk::new(&mut sink)
        .deserialize(&mut serde_json::Deserializer::from_str(json))
        .unwrap();
    sink.0
}

fn source_of(json: &str, needle: &str) -> Source {
    classify(json)
        .into_iter()
        .find(|(text, _)| text == needle)
        .unwrap_or_else(|| panic!("{needle} not found"))
        .1
}

#[test]
fn jcode_messages_classify_prompts_replies_tools_and_reasoning() {
    let json = r#"{"meta":{"title":"TITLE"},"append_messages":[
            {"id":"m1","role":"user","content":[{"type":"text","text":"PROMPT"}]},
            {"id":"m2","role":"user","content":[{"type":"text","text":"<system-reminder>REMINDER"}]},
            {"id":"m3","role":"assistant","content":[
                {"type":"reasoning_trace","text":"THOUGHT"},
                {"type":"text","text":"REPLY"},
                {"type":"tool_use","id":"t","name":"bash","input":{"command":"CMD","role":"user"}}]},
            {"id":"m4","role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"OUT"}]}]}"#;
    assert_eq!(source_of(json, "TITLE"), Source::Other);
    assert_eq!(source_of(json, "PROMPT"), Source::User);
    assert_eq!(source_of(json, "<system-reminder>REMINDER"), Source::Other);
    assert_eq!(source_of(json, "THOUGHT"), Source::Thinking);
    assert_eq!(source_of(json, "REPLY"), Source::Assistant);
    assert_eq!(source_of(json, "CMD"), Source::ToolInput);
    let with_intent = r#"{"role":"assistant","content":[
                {"type":"tool_use","id":"t","name":"bash","input":{"command":"CMD","intent":"WHY"}}]}"#;
    assert_eq!(source_of(with_intent, "WHY"), Source::Intent);
    assert_eq!(source_of(with_intent, "CMD"), Source::ToolInput);
    assert_eq!(source_of(json, "OUT"), Source::ToolOutput);
    // Identifiers beside a prompt are not something the user typed.
    assert_eq!(source_of(json, "m1"), Source::Other);
}

#[test]
fn claude_code_and_codex_records_classify() {
    let claude = r#"{"cwd":"/repo","type":"user","message":{"role":"user","content":[
            {"type":"tool_result","content":"RESULT"}]},"toolUseResult":{"stdout":"STDOUT"}}"#;
    assert_eq!(source_of(claude, "RESULT"), Source::ToolOutput);
    assert_eq!(source_of(claude, "STDOUT"), Source::ToolOutput);
    assert_eq!(source_of(claude, "/repo"), Source::Other);
    let thinking = r#"{"type":"assistant","message":{"role":"assistant","content":[
            {"type":"thinking","thinking":"PONDER"},{"type":"text","text":"ANSWER"}]}}"#;
    assert_eq!(source_of(thinking, "PONDER"), Source::Thinking);
    assert_eq!(source_of(thinking, "ANSWER"), Source::Assistant);
    let codex_prompt = r#"{"type":"response_item","payload":{"type":"message","role":"user",
            "content":[{"type":"input_text","text":"ASK"}]}}"#;
    assert_eq!(source_of(codex_prompt, "ASK"), Source::User);
    let codex_call = r#"{"type":"response_item","payload":{"type":"function_call",
            "arguments":"ARGS"}}"#;
    assert_eq!(source_of(codex_call, "ARGS"), Source::ToolInput);
    let codex_out = r#"{"type":"response_item","payload":{"type":"custom_tool_call_output",
            "output":"OUTPUT"}}"#;
    assert_eq!(source_of(codex_out, "OUTPUT"), Source::ToolOutput);
    let codex_event = r#"{"type":"event_msg","payload":{"type":"user_message","message":"SAID"}}"#;
    assert_eq!(source_of(codex_event, "SAID"), Source::User);
}

#[test]
fn weights_prefer_user_then_assistant_then_tools_and_thinking() {
    assert!(Source::User.weight() > Source::Intent.weight());
    assert!(Source::Intent.weight() > Source::Assistant.weight());
    for pair in Source::ALL.windows(2) {
        assert!(pair[0].weight() <= pair[1].weight());
    }
    assert!(Source::Assistant.weight() > Source::ToolInput.weight());
    assert!(Source::ToolInput.weight() > Source::ToolOutput.weight());
    assert_eq!(Source::Thinking.weight(), Source::ToolOutput.weight());
    assert_eq!(
        stronger(Some(Source::ToolOutput), Some(Source::User)),
        Some(Source::User)
    );
    assert_eq!(
        stronger(None, Some(Source::Thinking)),
        Some(Source::Thinking)
    );
    let tokens = vec!["deploy".to_owned(), "api".to_owned(), "zzz".to_owned()];
    let sources = metadata_sources(&["deploy the thing"], "deploy api", &tokens);
    assert_eq!(sources, [Some(Source::User), Some(Source::Other), None]);
    assert_eq!(source_weight(&sources), 10);
}

#[test]
fn index_header_ranks_project_above_ids_and_below_replies() {
    let index = crate::tui::session_picker::loading::build_search_index(
        "session_abc123",
        "jcode",
        "Fix picker",
        Some("/home/me/jcode"),
        None,
        &[],
    );
    let tokens: Vec<String> = ["abc123", "jcode", "fix"].map(String::from).into();
    assert_eq!(
        metadata_sources(&["fix picker"], &index, &tokens),
        [
            Some(Source::Other),
            Some(Source::Project),
            Some(Source::User)
        ]
    );
    assert!(Source::Project.weight() > Source::ToolInput.weight());
    assert!(Source::Project.weight() < Source::Assistant.weight());
}

#[test]
fn sectioned_index_reports_strongest_section_per_token() {
    let mut index = String::from("title words");
    push_mark(&mut index, Source::ToolOutput);
    index.push_str("grep zebra kiwi");
    push_mark(&mut index, Source::User);
    index.push_str("find the kiwi");
    push_mark(&mut index, Source::Thinking);
    index.push_str("pondering mango");
    let tokens: Vec<String> = ["zebra", "kiwi", "mango", "title"].map(String::from).into();
    assert_eq!(
        metadata_sources(&[], &index, &tokens),
        [
            Some(Source::ToolOutput),
            Some(Source::User),
            Some(Source::Thinking),
            Some(Source::Other),
        ]
    );
}

#[test]
fn buckets_keep_user_prompts_when_tool_output_floods_the_budget() {
    let mut buckets = SourceBuckets::default();
    let mut sink = BucketSink {
        buckets: &mut buckets,
        total: 1024,
    };
    Walk {
        sink: &mut sink,
        source: Source::User,
    }
    .deserialize(&mut serde_json::Deserializer::from_str(
        r#"[{"type":"text","text":"ORIGINAL ASK"}]"#,
    ))
    .unwrap();
    let flood = "x".repeat(4096);
    for _ in 0..8 {
        buckets.push(Source::ToolOutput, &flood, 1024);
    }
    let mut index = String::new();
    buckets.render(&mut index);
    let tokens = vec!["original".to_owned(), "ask".to_owned()];
    assert!(index.len() < 1024);
    assert_eq!(
        metadata_sources(&[], &index.to_lowercase(), &tokens),
        [Some(Source::User), Some(Source::User)]
    );
}
