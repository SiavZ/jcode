// Purpose: Exercise repeated IDs, orphan recovery and Vertex signatures across turns.
// Invariants: Pair repeated calls with outputs in order and retain the correct signature on each call.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/request/request_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// └── external: serde_json [test]
use super::build_chat_messages;
use jcode_message_types::{ContentBlock, Message, Role};
use serde_json::json;

fn tool_call(id: &str, output: &str) -> [Message; 2] {
    [
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: id.to_string(),
                name: "read".to_string(),
                input: json!({"path": output}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message::tool_result(id, output, false),
    ]
}

#[test]
fn chat_video_data_urls_preserve_media_types_and_order() {
    let messages = [Message::user_with_images(
        "Compare these",
        vec![
            ("video/mp4".into(), "+/8=".into()),
            ("image/png".into(), "aW1n".into()),
            ("video/webm".into(), "d2VibQ==".into()),
            ("video/quicktime".into(), "bW92".into()),
        ],
    )];
    let built = build_chat_messages(&messages, "", false, false, true);
    assert_eq!(
        built,
        vec![json!({"role":"user", "content":[
            {"type":"video_url", "video_url":{"url":"data:video/mp4;base64,+/8="}},
            {"type":"image_url", "image_url":{"url":"data:image/png;base64,aW1n"}},
            {"type":"video_url", "video_url":{"url":"data:video/webm;base64,d2VibQ=="}},
            {"type":"video_url", "video_url":{"url":"data:video/mov;base64,bW92"}},
            {"type":"text", "text":"Compare these"}
        ]})]
    );
    let no_images = build_chat_messages(&messages, "", false, false, false);
    assert_eq!(no_images[0]["content"][0], built[0]["content"][0]);
    assert_eq!(no_images[0]["content"][1]["type"], "text");
}

#[test]
fn repeated_tool_call_ids_get_their_own_outputs_in_order() {
    let messages = tool_call("read:0", "first output")
        .into_iter()
        .chain(tool_call("read_0", "second output"))
        .collect::<Vec<_>>();

    let api_messages = build_chat_messages(&messages, "", false, false, false);
    let outputs = api_messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap())
        .collect::<Vec<_>>();

    assert_eq!(outputs, ["first output", "second output"]);
}

#[test]
fn orphaned_tool_output_is_recovered_as_a_user_message() {
    let messages = vec![Message::tool_result("call_orphan", "orphan result", false)];

    let api_messages = build_chat_messages(&messages, "", false, false, false);

    assert_eq!(
        api_messages,
        vec![json!({
            "role": "user",
            "content": "[Recovered orphaned tool output: call_orphan]\norphan result"
        })]
    );
}

#[test]
fn multi_turn_replay_preserves_vertex_tool_call_thought_signatures() {
    let signed_turn = |id: &str, signature: &str| Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: id.to_string(),
            name: "read".to_string(),
            input: json!({"path": format!("{id}.txt")}),
            thought_signature: Some(signature.to_string()),
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let messages = vec![
        Message::user("first"),
        signed_turn("call_1", "signature-one"),
        Message::tool_result("call_1", "first result", false),
        Message::user("second"),
        signed_turn("call_2", "signature-two"),
        Message::tool_result("call_2", "second result", false),
    ];

    let api_messages = build_chat_messages(&messages, "", false, false, false);
    let assistant_calls = api_messages
        .iter()
        .filter(|message| message["role"] == "assistant")
        .map(|message| &message["tool_calls"][0])
        .collect::<Vec<_>>();

    assert_eq!(assistant_calls.len(), 2);
    assert_eq!(
        assistant_calls[0]["extra_content"]["google"]["thought_signature"],
        "signature-one"
    );
    assert_eq!(
        assistant_calls[1]["extra_content"]["google"]["thought_signature"],
        "signature-two"
    );
}
