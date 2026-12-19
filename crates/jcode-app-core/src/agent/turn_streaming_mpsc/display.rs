// Purpose: Hold live stream relay state and forward text, reasoning, provider-native tool items, generated images and rollbacks to attached clients.
// Invariants: Reasoning regions close before real output or tool rows, and rollbacks discard already relayed partial output.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/display.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;
pub(super) struct LiveStream {
    pub(super) inline_output_tap: bool,
    pub(super) inline_tap_last: Instant,
    pub(super) hidden_activity_last: Instant,
    pub(super) reasoning_open: bool,
    pub(super) relays_remote: bool,
    pub(super) relayed_rounds: Vec<(Vec<ContentBlock>, Vec<ContentBlock>)>,
    pub(super) provider_native_tracker: jcode_message_types::provider_native::ProviderNativeTracker,
    pub(super) tool_id_to_name: HashMap<String, String>,
}

impl LiveStream {
    pub(super) fn new(agent: &Agent) -> Self {
        // Inline swarm worker output tap: publish a throttled tail of the
        // in-progress assistant text to the bus so a coordinator can render
        // a live inline gallery viewport.
        let inline_output_tap = agent.inline_output_tap();
        let inline_tap_last = Instant::now()
            .checked_sub(std::time::Duration::from_millis(1000))
            .unwrap_or_else(Instant::now);
        // Completed remote tool rounds (assistant text + tool_use, then
        // tool_result), kept so the local transcript matches the gateway's.
        let relayed_rounds: Vec<(Vec<ContentBlock>, Vec<ContentBlock>)> = Vec::new();
        let relays_remote = agent.provider.relays_remote_agent_activity();
        // Whether a live reasoning region is currently streaming to the client.
        // Raw reasoning deltas are sent as `ReasoningDelta`; the client owns the
        // dim/italic styling and live partial-line rendering. We close the region
        // (via `ReasoningDone`) before real output or a tool call begins.
        let reasoning_open = false;
        // Last time hidden (non-displayed) reasoning activity was relayed
        // to clients as a keepalive; throttles issue #451 keepalives.
        let hidden_activity_last = Instant::now();
        let provider_native_tracker =
            jcode_message_types::provider_native::ProviderNativeTracker::default();
        let tool_id_to_name: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();

        Self {
            inline_output_tap,
            inline_tap_last,
            hidden_activity_last,
            reasoning_open,
            relays_remote,
            relayed_rounds,
            provider_native_tracker,
            tool_id_to_name,
        }
    }
}

impl Agent {
    pub(super) fn relay_native_item(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        provider: String,
        item: serde_json::Value,
    ) {
        if live.reasoning_open {
            live.reasoning_open = false;
            send_turn_event(
                event_tx,
                ServerEvent::ReasoningDone {
                    duration_secs: None,
                },
            );
        }
        // Render as a regular tool row: start, input, exec, done.
        use jcode_message_types::provider_native::ProviderNativeToolEvent;
        let already_open =
            jcode_message_types::provider_native::provider_native_display(&provider, &item)
                .is_some_and(|display| live.provider_native_tracker.is_started(&display.id));
        match live.provider_native_tracker.observe(&provider, &item) {
            Some(ProviderNativeToolEvent::Started { id, name, input }) => {
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolStart {
                        id: id.clone(),
                        name: name.clone(),
                    },
                );
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolInput {
                        id: Some(id.clone()),
                        delta: input.to_string(),
                    },
                );
                send_turn_event(event_tx, ServerEvent::ToolExec { id, name });
            }
            Some(ProviderNativeToolEvent::Completed {
                id,
                name,
                input,
                output,
                is_error,
            }) => {
                if already_open
                    && provider == jcode_message_types::provider_native::PROVIDER_NATIVE_OPENAI
                {
                    // OpenAI only supplies action/query metadata in
                    // the final snapshot, after execution started.
                    send_turn_event(
                        event_tx,
                        ServerEvent::ToolInput {
                            id: Some(id.clone()),
                            delta: input.to_string(),
                        },
                    );
                }
                if !already_open {
                    // Result without a start (e.g. OpenAI items
                    // arrive whole): open the row first.
                    send_turn_event(
                        event_tx,
                        ServerEvent::ToolStart {
                            id: id.clone(),
                            name: name.clone(),
                        },
                    );
                    send_turn_event(
                        event_tx,
                        ServerEvent::ToolInput {
                            id: Some(id.clone()),
                            delta: input.to_string(),
                        },
                    );
                    send_turn_event(
                        event_tx,
                        ServerEvent::ToolExec {
                            id: id.clone(),
                            name: name.clone(),
                        },
                    );
                }
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolDone {
                        id,
                        name,
                        output,
                        error: is_error.then(|| "Provider tool error".to_string()),
                    },
                );
            }
            None => {}
        }
        if let Some(display) =
            jcode_message_types::provider_native::provider_native_display(&provider, &item)
        {
            live.tool_id_to_name.insert(display.id, display.name);
        }
        round
            .provider_native_items
            .push(round.text_content.len(), provider, item);
    }

    pub(super) fn relay_text(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        text: String,
    ) -> EventAction {
        // Close any open reasoning region before real output so the
        // answer renders as a normal paragraph rather than as reasoning.
        if live.reasoning_open && !text.trim().is_empty() {
            live.reasoning_open = false;
            send_turn_event(
                event_tx,
                ServerEvent::ReasoningDone {
                    duration_secs: None,
                },
            );
        }
        if live.relays_remote
            && let Some(round) = take_relayed_round(
                &mut round.text_content,
                &mut round.tool_calls,
                &mut round.sdk_tool_results,
            )
        {
            live.relayed_rounds.push(round);
        }
        round.text_content.push_str(&text);
        if live.inline_output_tap {
            self.inline_tail.set_live(&round.text_content);
            if live.inline_tap_last.elapsed() >= std::time::Duration::from_millis(200) {
                live.inline_tap_last = Instant::now();
                self.publish_inline_tail();
            }
        }
        send_turn_event(event_tx, ServerEvent::TextDelta { text: text.clone() });
        if self.is_graceful_shutdown() {
            logging::info("Graceful shutdown during streaming - checkpointing partial response");
            send_turn_event(
                event_tx,
                ServerEvent::TextDelta {
                    text: "\n\n[generation interrupted - server reloading]".to_string(),
                },
            );
            round
                .text_content
                .push_str("\n\n[generation interrupted - server reloading]");
            return EventAction::End;
        }

        EventAction::Next
    }
    pub(super) fn start_streamed_tool(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        id: String,
        name: String,
    ) {
        if live.relays_remote
            && let Some(round) = take_relayed_round(
                &mut round.text_content,
                &mut round.tool_calls,
                &mut round.sdk_tool_results,
            )
        {
            live.relayed_rounds.push(round);
        }
        if round.streaming_tools.contains_key(&id)
            || round.tool_calls.iter().any(|tool: &ToolCall| tool.id == id)
        {
            return;
        }
        if live.reasoning_open {
            live.reasoning_open = false;
            send_turn_event(
                event_tx,
                ServerEvent::ReasoningDone {
                    duration_secs: None,
                },
            );
        }
        send_turn_event(
            event_tx,
            ServerEvent::ToolStart {
                id: id.clone(),
                name: name.clone(),
            },
        );
        live.tool_id_to_name.insert(id.clone(), name.clone());
        round.current_tool = Some(id.clone());
        round.streaming_tools.entry(id.clone()).or_insert_with(|| {
            (
                ToolCall {
                    id,
                    name,
                    input: serde_json::Value::Null,
                    intent: None,
                    thought_signature: None,
                },
                String::new(),
            )
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn relay_generated_image(
        &self,
        round: &mut StreamRound,
        event_tx: &BatchingSender,
        id: String,
        path: String,
        metadata_path: Option<String>,
        output_format: String,
        revised_prompt: Option<String>,
    ) {
        let rendered_image =
            crate::message::generated_image_rendered_image(&id, &path, &output_format);
        if self.provider.supports_image_input() {
            if let Some(blocks) = crate::message::generated_image_visual_context_blocks(
                &path,
                metadata_path.as_deref(),
                &output_format,
                revised_prompt.as_deref(),
            ) {
                round.generated_image_contexts.push(blocks);
            } else {
                crate::logging::warn(&format!(
                    "Generated image was not attached as visual context: {}",
                    path
                ));
            }
        }
        send_turn_event(
            event_tx,
            ServerEvent::GeneratedImage {
                id,
                path,
                metadata_path,
                output_format,
                revised_prompt,
            },
        );
        if let Some(image) = rendered_image {
            send_turn_event(
                event_tx,
                ServerEvent::SidePaneImages {
                    session_id: self.session.id.clone(),
                    images: vec![image],
                },
            );
        }
    }

    pub(super) fn rollback_client_output(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        api_start: Instant,
        attempt: u32,
        max: u32,
    ) {
        // A transient transport fault hit mid-stream after partial
        // output was already emitted; the provider is replaying the
        // request from the top. Discard everything accumulated for
        // this attempt so the replay doesn't duplicate output, and
        // tell the client to do the same.
        logging::warn(&format!(
            "Mid-stream retry rollback (attempt {}/{}): discarding partial output ({} text chars, {} tool calls)",
            attempt,
            max,
            round.text_content.len(),
            round.tool_calls.len(),
        ));
        log_agent_provider_stream_lifecycle(
            logging::LogLevel::Warn,
            self,
            "retry_rollback",
            api_start,
            vec![
                ("mode", "mpsc".to_string()),
                ("attempt", attempt.to_string()),
                ("max", max.to_string()),
                ("text_chars", round.text_content.len().to_string()),
                ("tool_calls", round.tool_calls.len().to_string()),
            ],
        );
        if live.inline_output_tap {
            // The provider replays from the top; drop the
            // discarded partial from the live tail too.
            self.inline_tail.clear_live();
        }
        round.rollback();
        live.tool_id_to_name.clear();
        live.relayed_rounds.clear();
        live.reasoning_open = false;
        live.provider_native_tracker.clear();
        send_turn_event(event_tx, ServerEvent::RetryRollback { attempt, max });
        send_turn_event(
            event_tx,
            ServerEvent::ConnectionPhase {
                phase: crate::message::ConnectionPhase::Retrying { attempt, max }.to_string(),
            },
        );
    }
}
