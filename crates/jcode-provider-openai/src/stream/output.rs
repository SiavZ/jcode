// Purpose: Translate completed output snapshots into text, citations, reasoning, tool, compaction and generated image events.
// Invariants: Avoid replaying streamed summaries twice and omit encoded image data from metadata sidecars.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream/output.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-openai/src/citations.rs
// ├── crates/jcode-provider-openai/src/stream/tools.rs
// ├── external: base64 [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/stream/output.rs
// └── crates/jcode-provider-openai/src/stream.rs
use super::tools::normalize_openai_tool_arguments;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use jcode_message_types::StreamEvent;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn handle_openai_output_item(
    item: Value,
    saw_text_delta: &mut bool,
    saw_thinking_delta: &mut bool,
    pending: &mut VecDeque<StreamEvent>,
) -> Option<StreamEvent> {
    let item_type = item.get("type")?.as_str()?;
    match item_type {
        "compaction" => {
            let encrypted_content = item
                .get("encrypted_content")
                .and_then(|v| v.as_str())
                .map(|value| value.to_string())?;
            return Some(StreamEvent::Compaction {
                trigger: "openai_native_auto".to_string(),
                pre_tokens: None,
                openai_encrypted_content: Some(encrypted_content),
            });
        }
        "function_call" | "custom_tool_call" => {
            let call_id = item["call_id"].as_str().unwrap_or("").to_string();
            let name = item["name"].as_str().unwrap_or("").to_string();
            let raw_arguments = item
                .get("arguments")
                .and_then(|v| v.as_str().map(|s| s.to_string()))
                .or_else(|| {
                    item.get("input").and_then(|v| {
                        if v.is_object() || v.is_array() {
                            Some(v.to_string())
                        } else {
                            v.as_str().map(|s| s.to_string())
                        }
                    })
                })
                .unwrap_or_else(|| "{}".to_string());
            let arguments = normalize_openai_tool_arguments(raw_arguments);

            pending.push_back(StreamEvent::ToolUseStart {
                id: call_id.clone(),
                name,
            });
            pending.push_back(StreamEvent::ToolInputDeltaFor {
                id: call_id.clone(),
                delta: arguments,
            });
            pending.push_back(StreamEvent::ToolUseEndFor { id: call_id });
            return pending.pop_front();
        }
        "image_generation_call" => {
            if let Some(event) = handle_openai_image_generation_item(&item, pending) {
                return Some(event);
            }
        }
        "web_search_call" => {
            // Hosted web search already ran on OpenAI's side. Keep the item
            // verbatim so it is replayed in later requests.
            return Some(StreamEvent::ProviderNative {
                provider: jcode_message_types::provider_native::PROVIDER_NATIVE_OPENAI.to_string(),
                item,
            });
        }
        "message" => {
            let mut text = String::new();
            let mut rendered = String::new();
            if let Some(content) = item.get("content").and_then(|v| v.as_array()) {
                for entry in content {
                    let entry_type = entry.get("type").and_then(|v| v.as_str());
                    if matches!(entry_type, Some("output_text") | Some("text"))
                        && let Some(t) = entry.get("text").and_then(|v| v.as_str())
                    {
                        text.push_str(t);
                        rendered.push_str(&crate::citations::render_annotated_text(
                            t,
                            entry.get("annotations"),
                        ));
                    }
                }
            }
            if *saw_text_delta {
                // URL annotations arrive after raw deltas. Correct only this
                // completed message, before TextDone closes its render frame.
                return (rendered != text).then_some(StreamEvent::TextSuffixReplace {
                    old_text: text,
                    new_text: rendered,
                });
            }
            return (!rendered.is_empty()).then_some(StreamEvent::TextDelta(rendered));
        }
        "reasoning" => {
            let id = item["id"].as_str().unwrap_or("").to_string();
            let mut summary = Vec::new();
            if let Some(summary_arr) = item.get("summary").and_then(|v| v.as_array()) {
                for summary_item in summary_arr {
                    if summary_item.get("type").and_then(|v| v.as_str()) == Some("summary_text")
                        && let Some(text) = summary_item.get("text").and_then(|v| v.as_str())
                    {
                        summary.push(text.to_string());
                    }
                }
            }
            let encrypted_content = item
                .get("encrypted_content")
                .and_then(|v| v.as_str())
                .map(|value| value.to_string());
            let status = item
                .get("status")
                .and_then(|v| v.as_str())
                .map(|value| value.to_string());

            if !id.is_empty() && (encrypted_content.is_some() || !summary.is_empty()) {
                pending.push_back(StreamEvent::OpenAIReasoning {
                    id,
                    summary: summary.clone(),
                    encrypted_content,
                    status,
                });
            }

            // Only replay the full summary when it was NOT already streamed
            // live via `response.reasoning_summary_text.delta`; otherwise the
            // thinking text renders twice (once streamed, once from item.done).
            if !summary.is_empty() && !*saw_thinking_delta {
                pending.push_back(StreamEvent::ThinkingStart);
                pending.push_back(StreamEvent::ThinkingDelta(summary.join("\n")));
                pending.push_back(StreamEvent::ThinkingEnd);
                return pending.pop_front();
            }
            return pending.pop_front();
        }
        _ => {}
    }

    None
}

fn handle_openai_image_generation_item(
    item: &Value,
    pending: &mut VecDeque<StreamEvent>,
) -> Option<StreamEvent> {
    let result_b64 = item.get("result")?.as_str()?;
    if result_b64.is_empty() {
        return None;
    }

    let image_bytes = match BASE64_STANDARD.decode(result_b64) {
        Ok(bytes) => bytes,
        Err(err) => {
            jcode_logging::warn(&format!(
                "OpenAI image_generation_call returned invalid base64: {}",
                err
            ));
            return Some(StreamEvent::TextDelta(
                "\n[Generated image received, but Jcode could not decode it.]\n".to_string(),
            ));
        }
    };

    let output_format = item
        .get("output_format")
        .and_then(|v| v.as_str())
        .unwrap_or("png");
    let extension = match output_format {
        "jpeg" | "jpg" => "jpg",
        "webp" => "webp",
        _ => "png",
    };
    let item_id = item.get("id").and_then(|v| v.as_str()).unwrap_or("image");
    let safe_id: String = item_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .take(80)
        .collect();
    let safe_id = if safe_id.is_empty() {
        "image".to_string()
    } else {
        safe_id
    };
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_else(|error| {
            jcode_logging::warn(&format!(
                "OpenAI image timestamp before Unix epoch: {error}"
            ));
            0
        });
    let dir = std::env::current_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join(".jcode")
        .join("generated-images");
    if let Err(err) = std::fs::create_dir_all(&dir) {
        jcode_logging::warn(&format!(
            "Failed to create OpenAI generated image directory: {}",
            err
        ));
        return Some(StreamEvent::TextDelta(format!(
            "\n[Generated image received ({} bytes), but Jcode could not save it.]\n",
            image_bytes.len()
        )));
    }

    let filename = format!("{}-{}.{}", timestamp_ms, safe_id, extension);
    let path = dir.join(filename);
    if let Err(err) = std::fs::write(&path, &image_bytes) {
        jcode_logging::warn(&format!("Failed to save OpenAI generated image: {}", err));
        return Some(StreamEvent::TextDelta(
            "\n[Generated image received, but Jcode could not save it.]\n".to_string(),
        ));
    }

    let metadata_path = path.with_extension("json");
    let mut response_item = item.clone();
    if let Some(object) = response_item.as_object_mut() {
        object.remove("result");
    }
    let revised_prompt = item
        .get("revised_prompt")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let metadata = serde_json::json!({
        "schema_version": 1,
        "provider": "openai",
        "native_tool": "image_generation",
        "id": item_id,
        "status": item.get("status").and_then(|v| v.as_str()),
        "created_at_unix_ms": timestamp_ms,
        "image_path": path.display().to_string(),
        "output_format": output_format,
        "byte_count": image_bytes.len(),
        "revised_prompt": revised_prompt,
        "response_item": response_item,
    });
    let metadata_path_string = match serde_json::to_vec_pretty(&metadata)
        .map_err(std::io::Error::from)
        .and_then(|bytes| std::fs::write(&metadata_path, bytes))
    {
        Ok(()) => Some(metadata_path.display().to_string()),
        Err(error) => {
            jcode_logging::warn(&format!(
                "Failed to save OpenAI generated image metadata: {error}"
            ));
            None
        }
    };

    let mut markdown = format!(
        "\n![Generated image]({})\n\nGenerated image saved to `{}`.",
        path.display(),
        path.display()
    );
    if let Some(metadata_path) = metadata_path_string.as_deref() {
        markdown.push_str(&format!("\nMetadata saved to `{}`.", metadata_path));
    }
    markdown.push('\n');

    pending.push_back(StreamEvent::TextDelta(markdown));

    Some(StreamEvent::GeneratedImage {
        id: item_id.to_string(),
        path: path.display().to_string(),
        metadata_path: metadata_path_string,
        output_format: output_format.to_string(),
        revised_prompt,
    })
}
