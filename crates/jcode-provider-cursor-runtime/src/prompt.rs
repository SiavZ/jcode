// Purpose: Flatten chat history into a bounded CLI prompt and construct the canonical fingerprint payload.
// Invariants: Skip reasoning blocks, truncate on character boundaries and preserve the existing JSON shape for empty system text.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/prompt.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/prompt.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use jcode_message_types::{ContentBlock, Message, Role};
use serde_json::{Value, json};

const MAX_PROMPT_CHARS: usize = 120_000;

pub(super) fn canonical_input_payload(model: &str, system: &str, prompt: &str) -> Value {
    json!({
        "model": model,
        "system": (!system.trim().is_empty()).then_some(system),
        "prompt": prompt,
    })
}

pub(super) fn build_cli_prompt(system: &str, messages: &[Message]) -> String {
    let mut out = String::new();

    if !system.trim().is_empty() {
        out.push_str("System:\n");
        out.push_str(system.trim());
        out.push_str("\n\n");
    }

    out.push_str("Conversation:\n");

    for message in messages {
        let role = match message.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        out.push_str(role);
        out.push_str(":\n");

        for block in &message.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    out.push_str(text);
                    out.push('\n');
                }
                ContentBlock::Reasoning { .. }
                | ContentBlock::ReasoningTrace { .. }
                | ContentBlock::AnthropicThinking { .. }
                | ContentBlock::OpenAIReasoning { .. } => {}
                ContentBlock::ToolUse { name, input, .. } => {
                    out.push_str("[tool_use ");
                    out.push_str(name);
                    out.push_str(" input=");
                    out.push_str(&input.to_string());
                    out.push_str("]\n");
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => {
                    out.push_str("[tool_result ");
                    out.push_str(tool_use_id);
                    out.push_str(" is_error=");
                    out.push_str(if is_error.unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    });
                    out.push_str("]\n");
                    out.push_str(content);
                    out.push('\n');
                }
                ContentBlock::Image { .. } => {
                    out.push_str("[image]\n");
                }
                ContentBlock::Video { .. } => {
                    out.push_str("[video]\n");
                }
                ContentBlock::OpenAICompaction { .. } => {
                    out.push_str("[openai native compaction]\n");
                }
                ContentBlock::ToolReference { .. } | ContentBlock::ProviderNative { .. } => {}
            }
        }
        out.push('\n');
    }

    out.push_str("Assistant:\n");

    if out.chars().count() <= MAX_PROMPT_CHARS {
        return out;
    }

    let mut kept = out.chars().rev().take(MAX_PROMPT_CHARS).collect::<Vec<_>>();
    kept.reverse();
    let tail: String = kept.into_iter().collect();
    format!(
        "[Earlier conversation truncated to fit prompt limits]\n\n{}",
        tail
    )
}

#[cfg(test)]
mod canonical_input_tests {
    use super::*;
    use jcode_provider_core::fingerprint::stable_hash_json;

    #[test]
    fn borrowed_cursor_fingerprint_matches_legacy_payload() {
        for system in ["", " \t\n", "  系統 🦀\nkeep whitespace  "] {
            let model = "cursor-test-model";
            let prompt = build_cli_prompt(system, &[]);
            let original_prompt = prompt.clone();
            let original_ptr = prompt.as_ptr();
            let legacy_items = vec![Value::String(prompt.clone())];
            let legacy_system =
                (!system.trim().is_empty()).then(|| Value::String(system.to_string()));
            let legacy_payload = json!({
                "model": model,
                "system": legacy_system.as_ref(),
                "prompt": &prompt,
            });
            let payload = canonical_input_payload(model, system, &prompt);
            let items = std::slice::from_ref(payload.get("prompt").unwrap());
            let system_value = payload.get("system").filter(|value| !value.is_null());

            assert_eq!(payload.as_object().unwrap().len(), 3);
            assert_eq!(payload, legacy_payload);
            assert_eq!(
                serde_json::to_vec(&payload).unwrap(),
                serde_json::to_vec(&legacy_payload).unwrap()
            );
            assert_eq!(
                stable_hash_json(&payload),
                stable_hash_json(&legacy_payload)
            );
            assert_eq!(items.len(), 1);
            assert!(std::ptr::eq(&items[0], &payload["prompt"]));
            assert_eq!(items, legacy_items);
            assert_eq!(stable_hash_json(items), stable_hash_json(&legacy_items));
            assert_eq!(
                stable_hash_json(&items[0]),
                stable_hash_json(&legacy_items[0])
            );
            assert_eq!(system_value, legacy_system.as_ref());
            assert_eq!(
                system_value.map(stable_hash_json),
                legacy_system.as_ref().map(stable_hash_json)
            );
            assert_eq!(payload["system"].is_null(), system.trim().is_empty());
            assert_eq!(payload["prompt"].as_str(), Some(original_prompt.as_str()));
            assert_eq!(prompt, original_prompt);
            assert_eq!(prompt.as_ptr(), original_ptr);
            // Like the CLI task, the caller can still move the original allocation.
            let moved_prompt = prompt;
            assert_eq!(moved_prompt.as_ptr(), original_ptr);
        }
    }
}
