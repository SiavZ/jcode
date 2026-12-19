// Purpose: Collect process and attribution samples for scheduled and event-driven memory logs.
// Invariants: Apply controller sampling decisions and restore the controller after recording each event.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory/totals.rs
// ├── external: chrono [runtime]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// └── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
mod totals;
use super::*;
use totals::client_runtime_totals_from_profile;

impl App {
    pub(super) fn note_runtime_memory_event(&mut self, category: &str, reason: &str) {
        self.note_runtime_memory_event_impl(category, reason, false);
    }

    pub(super) fn note_runtime_memory_event_force(&mut self, category: &str, reason: &str) {
        self.note_runtime_memory_event_impl(category, reason, true);
    }

    fn note_runtime_memory_event_impl(&mut self, category: &str, reason: &str, force: bool) {
        let Some(mut controller) = self.runtime_memory_log.take() else {
            return;
        };

        let event = if force {
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(category, reason)
                .with_session_id(self.session.id.clone())
                .force_attribution()
        } else {
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(category, reason)
                .with_session_id(self.session.id.clone())
        };

        let now = Instant::now();
        let should_write_process = controller.should_write_process_for_event(now, &event);
        let process_sample = if should_write_process {
            let sample = self.capture_runtime_memory_process_sample(
                &format!("process:event:{}", event.category),
                crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                    category: event.category.clone(),
                    reason: event.reason.clone(),
                    session_id: event.session_id.clone(),
                    detail: event.detail.clone(),
                },
                controller.build_sampling_for_process(Some(&event)),
            );
            controller.record_process_sample(now);
            Some(sample)
        } else {
            None
        };

        if let Some(sample) = process_sample.as_ref() {
            self.append_runtime_memory_sample(sample);
        }

        let mut wrote_attribution = false;
        let preflight_sample = if process_sample.is_none() && controller.can_write_attribution(now)
        {
            Some(self.capture_runtime_memory_process_sample(
                &format!("process:event-preflight:{}", event.category),
                crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                    category: event.category.clone(),
                    reason: "preflight".to_string(),
                    session_id: event.session_id.clone(),
                    detail: event.detail.clone(),
                },
                crate::runtime_memory_log::RuntimeMemoryLogSampling::default(),
            ))
        } else {
            None
        };
        let preflight = process_sample.as_ref().or(preflight_sample.as_ref());
        if let Some(preflight) = preflight
            && let Some(sampling) = controller.build_sampling_for_attribution(
                now,
                &preflight.process,
                Some(&event),
                None,
            )
        {
            let mut sample = self.capture_runtime_memory_attribution_sample(
                &format!("attribution:event:{}", event.category),
                crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                    category: event.category.clone(),
                    reason: event.reason.clone(),
                    session_id: event.session_id.clone(),
                    detail: event.detail.clone(),
                },
                sampling,
            );
            controller.finalize_attribution_totals(
                now,
                sample.process.os.as_ref().and_then(|os| os.pss_bytes),
                Some(sample.totals.total_attributed_bytes),
                &mut sample.sampling.threshold_reasons,
            );
            self.append_runtime_memory_sample(&sample);
            wrote_attribution = true;
        }

        if !wrote_attribution {
            controller.defer_event(event);
        }

        self.runtime_memory_log = Some(controller);
    }

    pub(super) fn maybe_capture_runtime_memory_heartbeat(&mut self) {
        let Some(mut controller) = self.runtime_memory_log.take() else {
            return;
        };

        let now = Instant::now();
        if controller.process_heartbeat_due(now) {
            let process_sample = self.capture_runtime_memory_process_sample(
                "process:heartbeat",
                crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                    category: "process_heartbeat".to_string(),
                    reason: "periodic".to_string(),
                    session_id: Some(self.session.id.clone()),
                    detail: None,
                },
                controller.build_sampling_for_process(None),
            );
            controller.record_process_sample(now);
            self.append_runtime_memory_sample(&process_sample);

            if let Some(sampling) =
                controller.build_sampling_for_attribution(now, &process_sample.process, None, None)
            {
                let mut sample = self.capture_runtime_memory_attribution_sample(
                    "attribution:process-heartbeat",
                    crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                        category: "process_heartbeat".to_string(),
                        reason: "threshold_flush".to_string(),
                        session_id: Some(self.session.id.clone()),
                        detail: None,
                    },
                    sampling,
                );
                controller.finalize_attribution_totals(
                    now,
                    sample.process.os.as_ref().and_then(|os| os.pss_bytes),
                    Some(sample.totals.total_attributed_bytes),
                    &mut sample.sampling.threshold_reasons,
                );
                self.append_runtime_memory_sample(&sample);
            }
        }

        if controller.attribution_heartbeat_due(now) {
            let preflight = self.capture_runtime_memory_process_sample(
                "process:attribution-preflight",
                crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                    category: "attribution_heartbeat".to_string(),
                    reason: "preflight".to_string(),
                    session_id: Some(self.session.id.clone()),
                    detail: None,
                },
                crate::runtime_memory_log::RuntimeMemoryLogSampling::default(),
            );
            if let Some(sampling) = controller.build_sampling_for_attribution(
                now,
                &preflight.process,
                None,
                Some("attribution_heartbeat"),
            ) {
                let mut sample = self.capture_runtime_memory_attribution_sample(
                    "attribution:heartbeat",
                    crate::runtime_memory_log::RuntimeMemoryLogTrigger {
                        category: "attribution_heartbeat".to_string(),
                        reason: "periodic".to_string(),
                        session_id: Some(self.session.id.clone()),
                        detail: None,
                    },
                    sampling,
                );
                controller.finalize_attribution_totals(
                    now,
                    sample.process.os.as_ref().and_then(|os| os.pss_bytes),
                    Some(sample.totals.total_attributed_bytes),
                    &mut sample.sampling.threshold_reasons,
                );
                self.append_runtime_memory_sample(&sample);
            } else {
                controller.mark_attribution_heartbeat_pending();
            }
        }

        self.runtime_memory_log = Some(controller);
    }

    fn capture_runtime_memory_process_sample(
        &self,
        source: &str,
        trigger: crate::runtime_memory_log::RuntimeMemoryLogTrigger,
        sampling: crate::runtime_memory_log::RuntimeMemoryLogSampling,
    ) -> crate::runtime_memory_log::ClientRuntimeMemorySample {
        let now = chrono::Utc::now();
        let process =
            crate::process_memory::snapshot_with_source(format!("client:runtime-log:{source}"));
        crate::runtime_memory_log::ClientRuntimeMemorySample {
            schema_version: 2,
            kind: "process".to_string(),
            timestamp: now.to_rfc3339(),
            timestamp_ms: now.timestamp_millis(),
            source: source.to_string(),
            trigger,
            sampling,
            client: self.runtime_memory_client_info(),
            process_diagnostics: crate::runtime_memory_log::build_process_diagnostics(&process),
            process,
            totals: crate::runtime_memory_log::ClientRuntimeMemoryTotals::default(),
            session: None,
            ui: None,
            ui_render: None,
            side_panel_render: None,
            markdown: None,
            mermaid: None,
            visual_debug: None,
        }
    }

    fn capture_runtime_memory_attribution_sample(
        &self,
        source: &str,
        trigger: crate::runtime_memory_log::RuntimeMemoryLogTrigger,
        sampling: crate::runtime_memory_log::RuntimeMemoryLogSampling,
    ) -> crate::runtime_memory_log::ClientRuntimeMemorySample {
        let now = chrono::Utc::now();
        let process =
            crate::process_memory::snapshot_with_source(format!("client:runtime-log:{source}"));
        let profile = self.runtime_memory_profile();
        let session = profile.get("session").cloned();
        let ui = profile.get("ui").cloned();
        let ui_render = profile.get("ui_render").cloned();
        let side_panel_render = profile.get("side_panel_render").cloned();
        let markdown = profile.get("markdown").cloned();
        let mermaid = profile.get("mermaid").cloned();
        let visual_debug = profile.get("visual_debug").cloned();
        let totals = client_runtime_totals_from_profile(&profile);

        crate::runtime_memory_log::ClientRuntimeMemorySample {
            schema_version: 2,
            kind: "attribution".to_string(),
            timestamp: now.to_rfc3339(),
            timestamp_ms: now.timestamp_millis(),
            source: source.to_string(),
            trigger,
            sampling,
            client: self.runtime_memory_client_info(),
            process_diagnostics: crate::runtime_memory_log::build_process_diagnostics(&process),
            process,
            totals,
            session,
            ui,
            ui_render,
            side_panel_render,
            markdown,
            mermaid,
            visual_debug,
        }
    }

    fn runtime_memory_client_info(&self) -> crate::runtime_memory_log::ClientRuntimeMemoryClient {
        crate::runtime_memory_log::ClientRuntimeMemoryClient {
            client_instance_id: self.remote_client_instance_id.clone(),
            session_id: self.session.id.clone(),
            remote_session_id: self.remote_session_id.clone(),
            provider: self.provider.name().to_string(),
            model: self.provider.model(),
            is_remote: self.is_remote,
            is_processing: self.is_processing,
            uptime_secs: self.app_started.elapsed().as_secs(),
        }
    }

    fn append_runtime_memory_sample(
        &self,
        sample: &crate::runtime_memory_log::ClientRuntimeMemorySample,
    ) {
        if let Err(err) = crate::runtime_memory_log::append_client_sample(sample) {
            crate::logging::info(&format!(
                "Client runtime memory logging sample failed: {}",
                err
            ));
            return;
        }
        let _ = crate::runtime_memory_log::prune_old_client_logs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_runtime_totals_include_ui_render_side_panel_render_and_remote_images() {
        let profile = serde_json::json!({
            "ui": {
                "images_and_views": {
                    "remote_side_pane_images_bytes": 4096,
                },
            },
            "ui_render": {
                "body_cache": {
                    "unique_prepared_bytes": 10,
                },
                "full_prep_cache": {
                    "unique_prepared_bytes": 20,
                },
                "visible_copy_targets": {
                    "estimate_bytes": 30,
                },
                "total_estimate_bytes": 60,
            },
            "side_panel_render": {
                "pinned_cache": {
                    "entries_bytes": 40,
                    "rendered_lines_bytes": 2,
                },
                "side_panel_markdown_cache": {
                    "entries_bytes": 50,
                    "key_bytes": 3,
                },
                "side_panel_render_cache": {
                    "entries_bytes": 60,
                    "key_bytes": 4,
                },
                "total_estimate_bytes": 159,
            },
            "mermaid": {
                "render_cache_metadata_estimate_bytes": 100,
                "image_state_protocol_min_estimate_bytes": 200,
                "source_cache_decoded_estimate_bytes": 300,
                "mermaid_working_set_estimate_bytes": 600,
            },
        });

        let totals = client_runtime_totals_from_profile(&profile);

        assert_eq!(totals.remote_side_pane_images_bytes, 4096);
        assert_eq!(totals.ui_body_cache_estimate_bytes, 10);
        assert_eq!(totals.ui_full_prep_cache_estimate_bytes, 20);
        assert_eq!(totals.ui_visible_copy_targets_estimate_bytes, 30);
        assert_eq!(totals.ui_render_total_estimate_bytes, 60);
        assert_eq!(totals.side_panel_pinned_cache_estimate_bytes, 42);
        assert_eq!(totals.side_panel_markdown_cache_estimate_bytes, 53);
        assert_eq!(totals.side_panel_render_cache_estimate_bytes, 64);
        assert_eq!(totals.side_panel_render_total_estimate_bytes, 159);
        assert_eq!(totals.mermaid_working_set_estimate_bytes, 600);
        assert_eq!(totals.mermaid_cache_metadata_estimate_bytes, 300);
        assert_eq!(totals.total_attributed_bytes, 4096 + 60 + 159 + 600);
    }
}
