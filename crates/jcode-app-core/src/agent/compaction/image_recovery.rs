// Purpose: Recover a rejected turn by stripping oversized inline images after a 413 or repairing the one identifiable invalid image after a provider image rejection.
// Invariants: Repair only a uniquely identified image present in the request, never guess from provider indices, and reset compaction, cache and provider session before retry.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/image_normalize.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── external: base64 [runtime]
// └── external: std [runtime]
use super::*;

impl Agent {
    /// Best-effort recovery after a provider HTTP 413 "request too large" error.
    ///
    /// This failure is caused by the serialized request body (dominated by inline
    /// base64 images) exceeding the provider's size cap, which is independent of
    /// the token context window. We strip oversized images from the persisted
    /// transcript, oldest-first, down to a conservative byte budget and reset the
    /// provider session/cache so the caller can retry the same turn immediately.
    pub(in crate::agent) fn try_recover_after_payload_too_large(&mut self, error: &str) -> bool {
        if !crate::compaction::is_request_payload_too_large_error(error) {
            return false;
        }

        let stripped = self
            .session
            .strip_oversized_images(crate::compaction::PAYLOAD_IMAGE_CHAR_BUDGET);
        if stripped == 0 {
            logging::warn(
                "Request-too-large recovery skipped: no oversized inline images to strip",
            );
            return false;
        }
        self.reset_after_transcript_image_rewrite();

        logging::warn(&format!(
            "Request body exceeded provider size limit; stripped {} oversized inline image(s) and retrying",
            stripped
        ));
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "payload_too_large_recovered",
                "request_payload_too_large",
            )
            .with_session_id(self.session.id.clone())
            .with_detail(format!("images_stripped={stripped}"))
            .force_attribution(),
        );

        true
    }

    /// Keep stored positions for images actually included in this request.
    /// Match newest occurrences first because compaction removes an older prefix.
    pub(in crate::agent) fn image_positions_for_request(
        &self,
        request: &[Message],
    ) -> Vec<(usize, usize)> {
        let mut remaining = std::collections::HashMap::new();
        for block in request.iter().flat_map(|message| &message.content) {
            if let ContentBlock::Image { media_type, data } = block {
                *remaining
                    .entry((media_type.as_str(), data.as_str()))
                    .or_insert(0usize) += 1;
            }
        }
        let mut positions = Vec::new();
        for (message_index, message) in self.session.messages.iter().enumerate().rev() {
            for (block_index, block) in message.content.iter().enumerate().rev() {
                if let ContentBlock::Image { media_type, data } = block
                    && let Some(count) = remaining.get_mut(&(media_type.as_str(), data.as_str()))
                    && *count > 0
                {
                    *count -= 1;
                    positions.push((message_index, block_index));
                }
            }
        }
        positions
    }

    /// Repair only a uniquely identifiable malformed/unsupported image. Provider
    /// error indices refer to the encoded request, not necessarily stored history
    /// (compaction, memory injection and provider encoding can change positions).
    /// Never guess from those indices or remove otherwise valid images.
    pub(in crate::agent) fn try_recover_after_image_rejection(
        &mut self,
        error: &str,
        image_positions: &[(usize, usize)],
    ) -> bool {
        use base64::Engine as _;

        if !crate::compaction::is_image_rejection_error(error) {
            return false;
        }
        let mut candidate = None;
        for &(message_index, block_index) in image_positions {
            let Some(ContentBlock::Image { media_type, data }) = self
                .session
                .messages
                .get(message_index)
                .and_then(|message| message.content.get(block_index))
            else {
                continue;
            };
            let normalized = base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .map_err(|_| "invalid base64 image data".to_string())
                .and_then(|bytes| {
                    crate::image_normalize::validate_image_bytes(&bytes)?;
                    crate::image_normalize::normalize_image_bytes(bytes)
                });
            let replacement = match normalized {
                Ok(image)
                    if image.converted_from.is_none()
                        && image.media_type.eq_ignore_ascii_case(media_type) =>
                {
                    continue;
                }
                Ok(image) => ContentBlock::Image {
                    media_type: image.media_type.into(),
                    data: base64::engine::general_purpose::STANDARD.encode(image.data),
                },
                Err(reason) => ContentBlock::Text {
                    text: format!("[Image omitted: {media_type}: {reason}]"),
                    cache_control: None,
                },
            };
            if candidate.is_some() {
                logging::warn("Image-rejection recovery skipped: ambiguous offending image");
                return false;
            }
            candidate = Some((message_index, block_index, replacement));
        }
        let Some((message_index, block_index, replacement)) = candidate else {
            logging::warn("Image-rejection recovery skipped: no identifiable invalid image");
            return false;
        };
        // Use the session mutation API to invalidate its provider-message cache.
        let mut messages = self.session.messages.clone();
        let content = &mut messages[message_index].content;
        // Keep parallel tool results contiguous when an unrepairable attachment
        // must become a note, matching outbound image-clamp behavior.
        if let ContentBlock::Text { text, .. } = &replacement
            && block_index > 0
            && let ContentBlock::ToolResult {
                content: result, ..
            } = &mut content[block_index - 1]
        {
            result.push('\n');
            result.push_str(text);
            content.remove(block_index);
            if let Some(ContentBlock::Text { text, .. }) = content.get(block_index)
                && text.starts_with("[Attached image associated with the preceding tool result: ")
            {
                let label = text.clone();
                content.remove(block_index);
                if let ContentBlock::ToolResult {
                    content: result, ..
                } = &mut content[block_index - 1]
                {
                    result.push('\n');
                    result.push_str(&label);
                }
            }
        } else {
            content[block_index] = replacement;
        }
        self.session.replace_messages(messages);
        self.reset_after_transcript_image_rewrite();
        if let Err(err) = self.session.save() {
            logging::warn(&format!(
                "Image-rejection recovery: failed to persist selective repair: {err}"
            ));
        }
        logging::warn(
            "Provider rejected an inline image; repaired one identified image and retrying",
        );
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "image_rejection_recovered",
                "provider_image_rejected",
            )
            .with_session_id(self.session.id.clone())
            .with_detail("images_repaired=1".to_string())
            .force_attribution(),
        );
        true
    }

    /// The transcript's images changed; reseed compaction bookkeeping and
    /// reset provider session/cache state so the retry sends the new payload.
    fn reset_after_transcript_image_rewrite(&mut self) {
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            let provider_messages = self.session.messages_for_provider();
            manager.reset();
            manager.set_context_cap_override(self.session.context_cap);
            manager
                .set_budget_for_provider(self.provider.input_token_limit(), self.provider.name());
            if let Some(state) = self.session.compaction.as_ref() {
                manager.restore_persisted_state_with(state, &provider_messages);
            } else {
                manager.seed_restored_messages_with(&provider_messages);
            }
            self.sync_session_compaction_state_from_manager(&manager);
        }

        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.locked_tools = None;
        self.provider_session_id = None;
        self.session.provider_session_id = None;
    }
}
