// Purpose: Build streaming generateContent requests, fingerprint canonical inputs and rebuild after learnable tool schema failures.
// Invariants: Omit the session ID on direct Developer API requests and retry only when recovery reports a new construct.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/onboarding.rs
// ├── crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini/src/thinking.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// └── crates/jcode-schema-dialect/tests/recovery_coverage.rs
use super::*;

impl GeminiProvider {
    /// Recover from a tool-schema rejection by learning what
    /// `generateContent` refused and re-sending the turn without it.
    ///
    /// jcode advertises every tool on every request, so one construct the
    /// endpoint dislikes 400s the whole session rather than one tool. The
    /// historical fix was to append the keyword to a deny-list and ship a
    /// release (#754, #655); this recovers in the same turn instead, and
    /// `jcode-schema-dialect` remembers it so later requests never send it.
    ///
    /// Returns `None` when the error is not a recoverable schema rejection,
    /// so the caller falls through to its normal error handling. The quirk
    /// store reports a construct as newly-learned only once, which is what
    /// bounds this to a single retry per distinct construct.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors stream_generate_content so the retry re-sends an identical turn"
    )]
    pub(super) async fn retry_after_schema_rejection(
        &self,
        error: &str,
        state: &GeminiRuntimeState,
        model: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
        thinking_mode: GeminiThinkingRequestMode,
    ) -> Option<Result<(reqwest::Response, GeminiSseEnvelope)>> {
        let dialect = &jcode_schema_dialect::registry::GEMINI;
        match jcode_schema_dialect::recover_from_error(error, dialect) {
            jcode_schema_dialect::RecoveryAction::NotSchemaRelated => None,
            jcode_schema_dialect::RecoveryAction::Unrecoverable { hint } => {
                jcode_base::logging::warn(&format!("Gemini tool-schema rejection: {hint}"));
                None
            }
            jcode_schema_dialect::RecoveryAction::RetryWithoutConstruct { description } => {
                jcode_base::logging::warn(&format!("Gemini {description}"));
                Some(
                    self.stream_generate_content(
                        state,
                        model,
                        messages,
                        tools,
                        system,
                        resume_session_id,
                        thinking_mode,
                    )
                    .await,
                )
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "explicit per-request parameters avoid hidden mutable state on GeminiProvider"
    )]
    pub(super) async fn stream_generate_content(
        &self,
        state: &GeminiRuntimeState,
        model: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
        thinking_mode: GeminiThinkingRequestMode,
    ) -> Result<(reqwest::Response, GeminiSseEnvelope)> {
        let generation_config =
            build_generation_config_for_thoughts_with_mode(model, thinking_mode);
        let request = CodeAssistGenerateRequest {
            model: model.to_string(),
            project: state.project_id.clone(),
            user_prompt_id: Uuid::new_v4().to_string(),
            request: VertexGenerateContentRequest {
                contents: build_contents(messages),
                system_instruction: build_system_instruction_with_tool_guard(
                    system,
                    !tools.is_empty(),
                ),
                tools: build_tools(tools),
                tool_config: if tools.is_empty() {
                    None
                } else {
                    Some(GeminiToolConfig {
                        function_calling_config: GeminiFunctionCallingConfig { mode: "AUTO" },
                    })
                },
                generation_config,
                session_id: Some(
                    resume_session_id
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(&state.session_id)
                        .to_string(),
                ),
            },
        };

        log_canonical_input(model, &request);

        match Self::auth_mode() {
            GeminiAuthMode::ApiKey(api_key) => {
                // The Developer API consumes the inner request body directly
                // (no Code Assist envelope) and emits bare
                // VertexGenerateContentResponse SSE frames.
                let mut inner = request.request;
                inner.session_id = None;
                let url = format!(
                    "{}/models/{}:streamGenerateContent?alt=sse",
                    Self::developer_api_base_url(),
                    model
                );
                let response = self
                    .post_sse_api_key(&url, &api_key, &inner, "streamGenerateContent")
                    .await
                    .context("Gemini streamGenerateContent failed")?;
                Ok((response, GeminiSseEnvelope::DeveloperApi))
            }
            GeminiAuthMode::Oauth => {
                let response = self
                    .post_sse("streamGenerateContent", &request)
                    .await
                    .context("Gemini streamGenerateContent failed")?;
                Ok((response, GeminiSseEnvelope::CodeAssist))
            }
        }
    }
}

fn canonical_payload(request: &CodeAssistGenerateRequest) -> Value {
    let mut payload = json!({
        "model": &request.model,
        "tool_config": &request.request.tool_config,
    });
    let Value::Object(object) = &mut payload else {
        return Value::Null;
    };
    for (field, value) in [
        ("contents", serde_json::to_value(&request.request.contents)),
        (
            "system_instruction",
            serde_json::to_value(&request.request.system_instruction),
        ),
        ("tools", serde_json::to_value(&request.request.tools)),
    ] {
        object.insert(
            field.into(),
            value.unwrap_or_else(|error| {
                jcode_base::logging::warn(&format!(
                    "Gemini canonical {field} serialization failed: {error}"
                ));
                Value::Null
            }),
        );
    }
    payload
}

// Keep diagnostic JSON trees in this synchronous frame, never across HTTP awaits.
fn log_canonical_input(model: &str, request: &CodeAssistGenerateRequest) {
    let payload = canonical_payload(request);
    let items = payload["contents"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    jcode_provider_core::fingerprint::log_provider_canonical_input(
        "gemini",
        model,
        "gemini_generate_content",
        &payload,
        items,
        payload
            .get("system_instruction")
            .filter(|value| !value.is_null()),
        payload.get("tools").filter(|value| !value.is_null()),
        request.request.tools.as_ref().map(Vec::len),
        &[
            (
                "session_id_present",
                request.request.session_id.is_some().to_string(),
            ),
            ("project_present", (!request.project.is_empty()).to_string()),
        ],
    );
}

#[cfg(test)]
mod canonical_input_tests {
    use super::*;
    use jcode_provider_gemini::{GeminiContent, GeminiFunctionDeclaration, GeminiPart, GeminiTool};

    #[test]
    fn canonical_payload_preserves_exact_schema_hashes_nulls_and_counts() {
        for variant in 0..3 {
            let content = GeminiContent {
                role: "user".into(),
                parts: vec![GeminiPart {
                    text: Some("hello 雪".into()),
                    ..Default::default()
                }],
            };
            let request = CodeAssistGenerateRequest {
                model: "fixture-model".into(),
                project: "project".into(),
                user_prompt_id: "volatile".into(),
                request: VertexGenerateContentRequest {
                    contents: vec![content.clone()],
                    system_instruction: (variant > 0).then(|| content.clone()),
                    tools: match variant {
                        0 => None,
                        1 => Some(vec![]),
                        _ => Some(vec![GeminiTool {
                            function_declarations: vec![GeminiFunctionDeclaration {
                                name: "lookup".into(),
                                description: "find".into(),
                                parameters: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
                            }],
                        }]),
                    },
                    tool_config: (variant > 0).then_some(GeminiToolConfig {
                        function_calling_config: GeminiFunctionCallingConfig { mode: "AUTO" },
                    }),
                    generation_config: None,
                    session_id: Some("session".into()),
                },
            };
            let original_wire = serde_json::to_vec(&request).unwrap();
            assert_eq!(
                replayable_json_body(&request).unwrap().as_ref(),
                serde_json::to_vec(&serde_json::to_value(&request).unwrap()).unwrap()
            );
            let contents = serde_json::to_value(&request.request.contents).unwrap();
            let system = request
                .request
                .system_instruction
                .as_ref()
                .map(|value| serde_json::to_value(value).unwrap());
            let tools = request
                .request
                .tools
                .as_ref()
                .map(|value| serde_json::to_value(value).unwrap());
            let legacy = json!({"model": request.model, "contents": contents, "system_instruction": system.as_ref(), "tools": tools.as_ref(), "tool_config": request.request.tool_config});
            let payload = canonical_payload(&request);
            assert_eq!(
                serde_json::to_vec(&payload).unwrap(),
                serde_json::to_vec(&legacy).unwrap()
            );
            assert_eq!(payload.as_object().unwrap().len(), 5);
            assert!(!payload.to_string().contains("volatile"));
            assert_eq!(payload["contents"].as_array().unwrap().len(), 1);
            assert_eq!(payload["system_instruction"].is_null(), variant == 0);
            assert_eq!(payload["tools"].is_null(), variant == 0);
            assert_eq!(
                request.request.tools.as_ref().map(Vec::len),
                match variant {
                    0 => None,
                    1 => Some(0),
                    _ => Some(1),
                }
            );
            let hash = jcode_provider_core::fingerprint::stable_hash_json;
            assert_eq!(hash(&payload), hash(&legacy));
            assert_eq!(hash(&payload["contents"]), hash(&contents));
            assert_eq!(
                payload
                    .get("system_instruction")
                    .filter(|value| !value.is_null())
                    .map(hash),
                system.as_ref().map(hash)
            );
            assert_eq!(
                payload
                    .get("tools")
                    .filter(|value| !value.is_null())
                    .map(hash),
                tools.as_ref().map(hash)
            );
            log_canonical_input("fixture-model", &request);
            assert_eq!(serde_json::to_vec(&request).unwrap(), original_wire);
        }
    }
}
