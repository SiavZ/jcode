// Purpose: Emit the latest cumulative provider usage on completion, error or cancellation.
// Invariants: Report each observed attempt once and clear resolved model metadata before the next attempt.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
type StreamUsageSink = fn(&str, ObservedStreamUsage, Option<&str>);

pub(in crate::agent) struct ObservedStreamUsage {
    input_includes_cache: Option<bool>,
    provider: String,
    model: String,
    counters: [Option<u64>; 4],
}

/// Keep the latest cumulative usage snapshot for one upstream response.
///
/// The drop path also runs when a task is cancelled or an error exits the loop.
/// Capture routing identity when usage arrives, rather than using the requested
/// model or consulting mutable routing state after compaction/tool execution.
pub(in crate::agent) struct StreamUsageRecorder<
    F: FnMut(&str, ObservedStreamUsage, Option<&str>) = StreamUsageSink,
> {
    session_id: String,
    observed: Option<ObservedStreamUsage>,
    resolved_model: Option<String>,
    emit: F,
}

impl StreamUsageRecorder {
    pub(in crate::agent) fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            observed: None,
            resolved_model: None,
            emit: record_partial_stream_usage,
        }
    }
}

impl<F: FnMut(&str, ObservedStreamUsage, Option<&str>)> StreamUsageRecorder<F> {
    pub(in crate::agent) fn observe(
        &mut self,
        provider: &str,
        model: &str,
        counters: [Option<u64>; 4],
        input_includes_cache: Option<bool>,
    ) {
        if counters.iter().any(Option::is_some) {
            self.observed = Some(ObservedStreamUsage {
                provider: provider.to_string(),
                model: model.to_string(),
                counters,
                input_includes_cache,
            });
        }
    }

    /// Metadata can arrive before or after the usage frame. Keep it until the
    /// attempt is emitted, without changing the user's selected route.
    pub(in crate::agent) fn resolve_model(&mut self, model: String) {
        let model = model.trim();
        if !model.is_empty() && model.len() <= 256 && !model.chars().any(char::is_control) {
            self.resolved_model = Some(model.to_string());
        }
    }

    pub(in crate::agent) fn finish(&mut self) {
        let resolved_model = self.resolved_model.take();
        if let Some(usage) = self.observed.take() {
            (self.emit)(&self.session_id, usage, resolved_model.as_deref());
        }
    }
}

impl<F: FnMut(&str, ObservedStreamUsage, Option<&str>)> Drop for StreamUsageRecorder<F> {
    fn drop(&mut self) {
        self.finish();
    }
}

/// A failed stream still consumed what the provider reported. No callback
/// occurs if the attempt had no counters, even on cancellation.
fn record_partial_stream_usage(
    session_id: &str,
    usage: ObservedStreamUsage,
    resolved_model: Option<&str>,
) {
    crate::telemetry::ProviderUsage::record_observation(
        &usage.provider,
        usage.counters,
        usage.input_includes_cache,
    );
    crate::telemetry::record_response_usage(
        Some(session_id),
        &usage.provider,
        &usage.model,
        resolved_model,
        crate::telemetry::UsageSource::Agent,
        usage.counters,
        usage.input_includes_cache,
    );
}

#[cfg(test)]
mod usage_capture_tests {
    use super::*;

    #[test]
    fn response_model_metadata_is_late_bound_and_cleared_between_attempts() {
        let mut reports = Vec::new();
        {
            let mut recorder = StreamUsageRecorder {
                session_id: "session".into(),
                observed: None,
                resolved_model: None,
                emit: |_: &str, usage: ObservedStreamUsage, resolved: Option<&str>| {
                    reports.push((usage.model, resolved.map(str::to_string), usage.counters));
                },
            };
            recorder.observe("openrouter", "high", [Some(20), Some(2), None, None], None);
            recorder.resolve_model("anthropic/claude-future-99".into());
            recorder.finish();
            // No metadata on the fallback attempt must not reuse the old ID.
            recorder.observe("openrouter", "high", [Some(30), Some(3), None, None], None);
            recorder.finish();
            // Nor can a metadata-only attempt leak into the next response.
            recorder.resolve_model("failed-metadata-only".into());
            recorder.finish();
            recorder.observe("openrouter", "coder", [Some(40), Some(4), None, None], None);
            recorder.resolve_model("actual-coder".into());
            recorder.resolve_model("\n\0".into());
            recorder.resolve_model("x".repeat(257));
            // Drop persists the last response with its valid metadata.
        }
        assert_eq!(reports.len(), 3);
        assert_eq!(reports[0].0, "high");
        assert_eq!(reports[0].1.as_deref(), Some("anthropic/claude-future-99"));
        assert_eq!(reports[1].1, None);
        assert_eq!(reports[2].0, "coder");
        assert_eq!(reports[2].1.as_deref(), Some("actual-coder"));
        assert_eq!(reports[2].2, [Some(40), Some(4), None, None]);
    }

    #[test]
    fn metadata_without_usage_does_not_invent_a_report() {
        let mut recorder = StreamUsageRecorder {
            session_id: "session".into(),
            observed: None,
            resolved_model: None,
            emit: |_: &str, _: ObservedStreamUsage, _: Option<&str>| {
                panic!("metadata is not usage")
            },
        };
        recorder.resolve_model("actual-model".into());
    }

    #[test]
    fn cumulative_usage_is_emitted_once_with_observed_fallback_identity() {
        let mut reports = Vec::new();
        {
            let mut recorder = StreamUsageRecorder {
                session_id: "worker-session".to_string(),
                observed: None,
                resolved_model: None,
                emit: |session: &str, usage: ObservedStreamUsage, _: Option<&str>| {
                    reports.push((
                        session.to_string(),
                        usage.provider,
                        usage.model,
                        usage.counters,
                        usage.input_includes_cache,
                    ));
                },
            };
            recorder.observe(
                "anthropic",
                "requested",
                [Some(10), Some(1), None, None],
                None,
            );
            recorder.observe(
                "anthropic",
                "served-fallback",
                [Some(10), Some(5), Some(100), None],
                Some(false),
            );
            recorder.finish();
            recorder.finish();
        }
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].0, "worker-session");
        assert_eq!(reports[0].2, "served-fallback");
        assert_eq!(reports[0].4, Some(false));
        assert_eq!(reports[0].3, [Some(10), Some(5), Some(100), None]);
    }

    #[test]
    fn error_exit_preserves_cached_only_usage_without_inventing_unreported_tokens() {
        let mut reports = Vec::new();
        let result: Result<(), ()> = {
            let mut recorder = StreamUsageRecorder {
                session_id: "worker-session".to_string(),
                observed: None,
                resolved_model: None,
                emit: |_: &str, usage: ObservedStreamUsage, _: Option<&str>| {
                    reports.push(usage.counters)
                },
            };
            recorder.observe("anthropic", "model", [None, None, None, Some(20)], None);
            Err(())
        };
        assert!(result.is_err());
        assert_eq!(reports, vec![[None, None, None, Some(20)]]);
        {
            let _unobserved = StreamUsageRecorder {
                session_id: "worker-session".to_string(),
                observed: None,
                resolved_model: None,
                emit: |_: &str, _: ObservedStreamUsage, _: Option<&str>| {
                    panic!("invented unreported usage")
                },
            };
        }
    }

    #[tokio::test]
    async fn aborting_a_stream_task_preserves_already_observed_usage() {
        let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = reports.clone();
        let (ready, observed) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut recorder = StreamUsageRecorder {
                session_id: "worker-session".to_string(),
                observed: None,
                resolved_model: None,
                emit: move |_: &str, usage: ObservedStreamUsage, _: Option<&str>| {
                    captured
                        .lock()
                        .unwrap()
                        .push((usage.counters, usage.input_includes_cache))
                },
            };
            recorder.observe(
                "worker",
                "served-model",
                [Some(100), Some(7), Some(90), None],
                Some(true),
            );
            ready.send(()).unwrap();
            std::future::pending::<()>().await;
            recorder.finish();
        });
        observed.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            *reports.lock().unwrap(),
            vec![([Some(100), Some(7), Some(90), None], Some(true))]
        );
    }
}
