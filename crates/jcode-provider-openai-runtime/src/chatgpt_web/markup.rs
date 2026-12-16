// Purpose: Join visible assistant fragments and strip renderer wrappers outside quoted tool arguments.
// Invariants: Preserve quoted marker text and escaped quotes inside an envelope.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/markup.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/markup.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/envelope_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/protocol.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/sandbox.rs
// └── crates/jcode-provider-openai-runtime/src/chatgpt_web/tests.rs

//! Remove renderer decoration without rewriting JSON tool arguments.

pub(super) const TOOL_CALL_START: &str = "<jcode_tool_call>";
pub(super) const TOOL_CALL_END: &str = "</jcode_tool_call>";

/// The visible answer of one turn. ChatGPT may split it into a progress note
/// written before its own tool use and the final message. Keep both.
pub(super) fn transcript_answer(texts: &[&str]) -> String {
    texts
        .iter()
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn strip_web_markup(response: &str) -> String {
    let mut text = String::with_capacity(response.len());
    let mut rest = response;
    let (mut in_tool, mut in_string, mut escaped) = (false, false, false);
    while !rest.is_empty() {
        if !in_string {
            if rest.starts_with(TOOL_CALL_START) {
                in_tool = true;
                text.push_str(TOOL_CALL_START);
                rest = &rest[TOOL_CALL_START.len()..];
                continue;
            }
            if rest.starts_with(TOOL_CALL_END) {
                in_tool = false;
                text.push_str(TOOL_CALL_END);
                rest = &rest[TOOL_CALL_END.len()..];
                continue;
            }
            if let Some(tag) = ["<escape>", "</escape>"]
                .into_iter()
                .find(|tag| rest.starts_with(*tag))
            {
                rest = &rest[tag.len()..];
                continue;
            }
            if rest.starts_with("<Cite ")
                && let Some(end) = rest.find("/>")
            {
                text.truncate(text.trim_end_matches(' ').len());
                rest = &rest[end + 2..];
                continue;
            }
        }
        let ch = rest.chars().next().expect("nonempty suffix");
        text.push(ch);
        rest = &rest[ch.len_utf8()..];
        if in_tool {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
            } else if ch == '"' {
                in_string = true;
            }
        }
    }
    text
}
