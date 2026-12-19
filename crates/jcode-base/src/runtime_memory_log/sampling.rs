// Purpose: Schedule process and attribution samples from heartbeats, queued events and memory deltas.
// Invariants: Enforce minimum spacing, bound pending events and update attribution baselines only on finalization.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/runtime_memory_log_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
use super::*;

const MAX_PENDING_EVENTS: usize = 64;
const MAX_PENDING_CATEGORIES: usize = 8;

#[derive(Debug)]
pub struct RuntimeMemoryLogController {
    config: RuntimeMemoryLogConfig,
    last_process_sample_at: Option<Instant>,
    last_attribution_at: Option<Instant>,
    last_attribution_pss_bytes: Option<u64>,
    last_attribution_total_json_bytes: Option<u64>,
    pending_events: Vec<RuntimeMemoryLogEvent>,
    pending_attribution_heartbeat: bool,
}

impl RuntimeMemoryLogController {
    pub fn new(config: RuntimeMemoryLogConfig) -> Self {
        Self {
            config,
            last_process_sample_at: None,
            last_attribution_at: None,
            last_attribution_pss_bytes: None,
            last_attribution_total_json_bytes: None,
            pending_events: Vec::new(),
            pending_attribution_heartbeat: false,
        }
    }

    pub fn config(&self) -> &RuntimeMemoryLogConfig {
        &self.config
    }

    pub fn process_heartbeat_due(&self, now: Instant) -> bool {
        self.last_process_sample_at
            .map(|last| now.duration_since(last) >= self.config.process_interval)
            .unwrap_or(true)
    }

    pub fn attribution_heartbeat_due(&self, now: Instant) -> bool {
        self.last_attribution_at
            .map(|last| now.duration_since(last) >= self.config.attribution_interval)
            .unwrap_or(true)
    }

    pub fn should_write_process_for_event(
        &self,
        now: Instant,
        event: &RuntimeMemoryLogEvent,
    ) -> bool {
        event.force_attribution
            || self
                .last_process_sample_at
                .map(|last| {
                    now.saturating_duration_since(last) >= self.config.event_process_min_spacing
                })
                .unwrap_or(true)
    }

    pub fn record_process_sample(&mut self, now: Instant) {
        self.last_process_sample_at = Some(now);
    }

    pub fn defer_event(&mut self, event: RuntimeMemoryLogEvent) {
        if self.pending_events.len() >= MAX_PENDING_EVENTS {
            let overflow = self.pending_events.len() + 1 - MAX_PENDING_EVENTS;
            self.pending_events.drain(0..overflow);
        }
        self.pending_events.push(event);
    }

    pub fn can_write_attribution(&self, now: Instant) -> bool {
        self.last_attribution_at
            .map(|last| now.saturating_duration_since(last) >= self.config.attribution_min_spacing)
            .unwrap_or(true)
    }

    pub fn mark_attribution_heartbeat_pending(&mut self) {
        self.pending_attribution_heartbeat = true;
    }

    pub fn build_sampling_for_process(
        &self,
        event: Option<&RuntimeMemoryLogEvent>,
    ) -> RuntimeMemoryLogSampling {
        let mut pending_categories = pending_categories(&self.pending_events);
        if let Some(event) = event
            && !pending_categories
                .iter()
                .any(|value| value == &event.category)
            && pending_categories.len() < MAX_PENDING_CATEGORIES
        {
            pending_categories.push(event.category.clone());
        }
        RuntimeMemoryLogSampling {
            forced: event.map(|value| value.force_attribution).unwrap_or(false),
            threshold_reasons: Vec::new(),
            pending_event_count: self.pending_events.len(),
            pending_categories,
        }
    }

    pub fn build_sampling_for_attribution(
        &self,
        now: Instant,
        process: &crate::process_memory::ProcessMemorySnapshot,
        event: Option<&RuntimeMemoryLogEvent>,
        heartbeat_reason: Option<&str>,
    ) -> Option<RuntimeMemoryLogSampling> {
        if !self.can_write_attribution(now) {
            return None;
        }

        let mut threshold_reasons = Vec::new();
        let mut forced = false;
        if let Some(event) = event
            && event.force_attribution
        {
            forced = true;
            threshold_reasons.push(format!("event:{}", event.category));
        }
        if !self.pending_events.is_empty() {
            threshold_reasons.push("pending_events".to_string());
            if self
                .pending_events
                .iter()
                .any(|value| value.force_attribution)
            {
                forced = true;
            }
        }
        if self.pending_attribution_heartbeat || heartbeat_reason.is_some() {
            threshold_reasons.push(
                heartbeat_reason
                    .unwrap_or("attribution_heartbeat")
                    .to_string(),
            );
        }
        if self.last_attribution_at.is_none() {
            threshold_reasons.push("initial_attribution".to_string());
        }
        if let Some(pss_reason) = self.pss_delta_reason(process) {
            threshold_reasons.push(pss_reason);
        }

        if threshold_reasons.is_empty() {
            return None;
        }

        Some(RuntimeMemoryLogSampling {
            forced,
            threshold_reasons,
            pending_event_count: self.pending_events.len(),
            pending_categories: pending_categories(&self.pending_events),
        })
    }

    pub fn finalize_attribution_sample(
        &mut self,
        now: Instant,
        sample: &mut ServerRuntimeMemorySample,
    ) {
        let pss_bytes = sample.process.os.as_ref().and_then(|os| os.pss_bytes);
        if let Some(sessions) = sample.sessions.as_ref() {
            self.finalize_attribution_totals(
                now,
                pss_bytes,
                Some(sessions.total_json_bytes),
                &mut sample.sampling.threshold_reasons,
            );
            return;
        }
        self.finalize_attribution_totals(
            now,
            pss_bytes,
            None,
            &mut sample.sampling.threshold_reasons,
        );
    }

    pub fn finalize_attribution_totals(
        &mut self,
        now: Instant,
        pss_bytes: Option<u64>,
        total_json_bytes: Option<u64>,
        threshold_reasons: &mut Vec<String>,
    ) {
        if let Some(total_json_bytes) = total_json_bytes {
            if let Some(last_total_json_bytes) = self.last_attribution_total_json_bytes {
                let delta = total_json_bytes.abs_diff(last_total_json_bytes);
                if delta >= self.config.attribution_json_delta_threshold_bytes {
                    threshold_reasons.push(format!(
                        "attributed_json_delta>= {} MB",
                        bytes_to_mb_string(delta)
                    ));
                }
            }
            self.last_attribution_total_json_bytes = Some(total_json_bytes);
        }
        self.last_attribution_pss_bytes = pss_bytes;
        self.last_attribution_at = Some(now);
        self.pending_events.clear();
        self.pending_attribution_heartbeat = false;
    }

    fn pss_delta_reason(
        &self,
        process: &crate::process_memory::ProcessMemorySnapshot,
    ) -> Option<String> {
        let current_pss = process.os.as_ref()?.pss_bytes?;
        let last_pss = self.last_attribution_pss_bytes?;
        let delta = current_pss.abs_diff(last_pss);
        if delta >= self.config.pss_delta_threshold_bytes {
            Some(format!("pss_delta>= {} MB", bytes_to_mb_string(delta)))
        } else {
            None
        }
    }
}

fn pending_categories(events: &[RuntimeMemoryLogEvent]) -> Vec<String> {
    let mut categories = Vec::new();
    for event in events {
        if categories.iter().any(|value| value == &event.category) {
            continue;
        }
        categories.push(event.category.clone());
        if categories.len() >= MAX_PENDING_CATEGORIES {
            break;
        }
    }
    categories
}

fn bytes_to_mb_string(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}
