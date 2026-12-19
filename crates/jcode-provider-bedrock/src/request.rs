// Purpose: Convert messages, images, tool schemas and sampling settings into Bedrock request values.
// Invariants: Check image format and encoding, widen unsupported root schema branches and omit sampling controls on Opus 5.5.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── external: anyhow [runtime]
// ├── external: aws-sdk-bedrockruntime [runtime]
// ├── external: aws-smithy-types [runtime]
// ├── external: base64 [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// └── crates/jcode-provider-bedrock/src/tests/inference.rs
use super::*;

impl BedrockProvider {
    pub(super) fn json_to_document(value: &serde_json::Value) -> aws_smithy_types::Document {
        match value {
            serde_json::Value::Null => aws_smithy_types::Document::Null,
            serde_json::Value::Bool(v) => aws_smithy_types::Document::Bool(*v),
            serde_json::Value::Number(n) => {
                if let Some(v) = n.as_u64() {
                    aws_smithy_types::Document::from(v)
                } else if let Some(v) = n.as_i64() {
                    aws_smithy_types::Document::from(v)
                } else if let Some(v) = n.as_f64() {
                    aws_smithy_types::Document::from(v)
                } else {
                    aws_smithy_types::Document::Null
                }
            }
            serde_json::Value::String(v) => aws_smithy_types::Document::String(v.clone()),
            serde_json::Value::Array(values) => aws_smithy_types::Document::Array(
                values.iter().map(Self::json_to_document).collect(),
            ),
            serde_json::Value::Object(map) => aws_smithy_types::Document::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), Self::json_to_document(value)))
                    .collect::<HashMap<_, _>>(),
            ),
        }
    }

    /// Bedrock Converse rejects JSON Schema combinators at a tool input
    /// schema's top level. Preserve the common object fields and widen variant
    /// branches into one object. Runtime deserialization remains responsible
    /// for enforcing action-specific combinations.
    pub(super) fn bedrock_input_schema(schema: &Value) -> Value {
        let Value::Object(source) = schema else {
            return json!({"type": "object", "properties": {}});
        };

        let mut output = source.clone();
        let mut merged_properties = output
            .get("properties")
            .and_then(Value::as_object)
            .map_or_else(serde_json::Map::new, Clone::clone);
        let mut all_of_required = Vec::new();

        for keyword in ["oneOf", "anyOf", "allOf"] {
            let Some(branches) = output
                .remove(keyword)
                .and_then(|value| value.as_array().cloned())
            else {
                continue;
            };
            for branch in branches {
                let Some(branch) = branch.as_object() else {
                    continue;
                };
                if let Some(properties) = branch.get("properties").and_then(Value::as_object) {
                    for (name, property) in properties {
                        merged_properties
                            .entry(name.clone())
                            .or_insert_with(|| property.clone());
                    }
                }
                if keyword == "allOf"
                    && let Some(required) = branch.get("required").and_then(Value::as_array)
                {
                    for name in required.iter().filter_map(Value::as_str) {
                        if !all_of_required.iter().any(|existing| existing == name) {
                            all_of_required.push(name.to_string());
                        }
                    }
                }
            }
        }

        output.insert("type".to_string(), Value::String("object".to_string()));
        output.insert("properties".to_string(), Value::Object(merged_properties));
        if !all_of_required.is_empty() {
            let required = output
                .entry("required".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(required) = required {
                for name in all_of_required {
                    if !required
                        .iter()
                        .any(|existing| existing.as_str() == Some(&name))
                    {
                        required.push(Value::String(name));
                    }
                }
            }
        }
        Value::Object(output)
    }

    fn image_format_for_media_type(media_type: &str) -> Option<ImageFormat> {
        match media_type.trim().to_ascii_lowercase().as_str() {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::Webp),
            _ => None,
        }
    }

    fn image_block(media_type: &str, data: &str) -> Result<ImageBlock> {
        let format = Self::image_format_for_media_type(media_type).ok_or_else(|| {
            anyhow::anyhow!(
                "Bedrock image input does not support media type `{}`",
                media_type
            )
        })?;
        let bytes = BASE64.decode(data).with_context(|| {
            format!("Failed to decode {} image payload for Bedrock", media_type)
        })?;
        ImageBlock::builder()
            .format(format)
            .source(ImageSource::Bytes(Blob::new(bytes)))
            .build()
            .context("Failed to build Bedrock image block")
    }

    pub(super) fn to_bedrock_messages(
        messages: &[JMessage],
        allow_images: bool,
    ) -> Result<Vec<Message>> {
        messages
            .iter()
            .filter_map(|msg| {
                let role = match msg.role {
                    JRole::User => ConversationRole::User,
                    JRole::Assistant => ConversationRole::Assistant,
                };
                let mut content = Vec::new();
                for block in &msg.content {
                    match block {
                        JContentBlock::Text { text, .. } => {
                            content.push(ContentBlock::Text(text.clone()))
                        }
                        JContentBlock::Image { media_type, data } => {
                            if !allow_images {
                                return Some(Err(anyhow::anyhow!(
                                    "Current Bedrock model does not advertise image input support"
                                )));
                            }
                            match Self::image_block(media_type, data) {
                                Ok(image) => content.push(ContentBlock::Image(image)),
                                Err(err) => return Some(Err(err)),
                            }
                        }
                        JContentBlock::ToolResult {
                            tool_use_id,
                            content: text,
                            is_error,
                        } => {
                            let status = if is_error.unwrap_or(false) {
                                aws_sdk_bedrockruntime::types::ToolResultStatus::Error
                            } else {
                                aws_sdk_bedrockruntime::types::ToolResultStatus::Success
                            };
                            let result =
                                match aws_sdk_bedrockruntime::types::ToolResultBlock::builder()
                                    .tool_use_id(tool_use_id)
                                    .status(status)
                                    .content(
                                        aws_sdk_bedrockruntime::types::ToolResultContentBlock::Text(
                                            text.clone(),
                                        ),
                                    )
                                    .build()
                                {
                                    Ok(result) => result,
                                    Err(err) => return Some(Err(anyhow::anyhow!(err))),
                                };
                            content.push(ContentBlock::ToolResult(result));
                        }
                        JContentBlock::ToolUse {
                            id, name, input, ..
                        } => {
                            let tool_use =
                                match aws_sdk_bedrockruntime::types::ToolUseBlock::builder()
                                    .tool_use_id(id)
                                    .name(name)
                                    .input(Self::json_to_document(input))
                                    .build()
                                {
                                    Ok(tool_use) => tool_use,
                                    Err(err) => return Some(Err(anyhow::anyhow!(err))),
                                };
                            content.push(ContentBlock::ToolUse(tool_use));
                        }
                        _ => {}
                    }
                }
                if content.is_empty() {
                    return None;
                }
                Some(
                    Message::builder()
                        .role(role)
                        .set_content(Some(content))
                        .build()
                        .map_err(|err| anyhow::anyhow!(err)),
                )
            })
            .collect()
    }

    pub(super) fn tool_config(tools: &[ToolDefinition]) -> Option<ToolConfiguration> {
        if tools.is_empty() {
            return None;
        }
        let bedrock_tools = tools
            .iter()
            .filter_map(|tool| {
                let input_schema = Self::bedrock_input_schema(&tool.input_schema);
                let schema = ToolInputSchema::Json(Self::json_to_document(&input_schema));
                match ToolSpecification::builder()
                    .name(&tool.name)
                    .description(tool.description.clone())
                    .input_schema(schema)
                    .build()
                {
                    Ok(spec) => Some(Tool::ToolSpec(spec)),
                    Err(error) => {
                        jcode_logging::warn(&format!("Skipping invalid Bedrock tool: {error}"));
                        None
                    }
                }
            })
            .collect::<Vec<_>>();
        if bedrock_tools.is_empty() {
            None
        } else {
            match ToolConfiguration::builder()
                .set_tools(Some(bedrock_tools))
                .build()
            {
                Ok(config) => Some(config),
                Err(error) => {
                    jcode_logging::warn(&format!(
                        "Omitting invalid Bedrock tool configuration: {error}"
                    ));
                    None
                }
            }
        }
    }

    pub(super) fn inference_config(model: &str) -> Option<InferenceConfiguration> {
        fn setting(key: &str) -> Option<String> {
            match jcode_env::var(key) {
                Ok(value) => Some(value),
                Err(std::env::VarError::NotPresent) => None,
                Err(std::env::VarError::NotUnicode(_)) => {
                    jcode_logging::warn(&format!("Ignoring non-Unicode {key}"));
                    None
                }
            }
        }
        fn number<T: std::str::FromStr>(key: &str, valid: impl FnOnce(&T) -> bool) -> Option<T> {
            match setting(key)?.trim().parse::<T>() {
                Ok(value) if valid(&value) => Some(value),
                _ => {
                    jcode_logging::warn(&format!("Ignoring invalid {key}"));
                    None
                }
            }
        }
        let max_tokens = number::<i32>("JCODE_BEDROCK_MAX_TOKENS", |v| *v > 0);
        let probability = |key| number::<f32>(key, |v| (0.0..=1.0).contains(v));
        let temperature = probability("JCODE_BEDROCK_TEMPERATURE");
        let top_p = probability("JCODE_BEDROCK_TOP_P");
        let stop_sequences = setting("JCODE_BEDROCK_STOP_SEQUENCES")
            .map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty());
        // Opus 5.5 rejects non-default sampling parameters. Omit them,
        // including legacy environment overrides, while preserving token/stop settings.
        let (temperature, top_p) = if Self::normalize_model_id(model) == DEFAULT_MODEL {
            (None, None)
        } else {
            (temperature, top_p)
        };
        if max_tokens.is_none()
            && temperature.is_none()
            && top_p.is_none()
            && stop_sequences.is_none()
        {
            return None;
        }
        Some(
            InferenceConfiguration::builder()
                .set_max_tokens(max_tokens)
                .set_temperature(temperature)
                .set_top_p(top_p)
                .set_stop_sequences(stop_sequences)
                .build(),
        )
    }
}
