// Purpose: Record arrival and reveal events and summarize sizes, gaps and 100 millisecond bucket variation.
// Invariants: Ignore zero-length events and cap each series at 4096 entries while separating text and reasoning statistics.
// Outbound module/file tree:
// crates/jcode-tui-core/src/stream_buffer/jitter.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-core/src/stream_buffer/jitter.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// └── crates/jcode-tui-core/src/stream_buffer/tests.rs
use serde::Serialize;
use std::collections::VecDeque;
use std::time::Instant;

/// Maximum jitter-recorder events retained per series (arrivals / reveals).
const JITTER_EVENT_CAP: usize = 4096;

/// Kind of streamed content moving through the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StreamKind {
    /// Normal assistant answer text.
    Text,
    /// Reasoning ("thinking") text, rendered dim+italic by the app.
    Reasoning,
}

// ---------------------------------------------------------------------------
// Jitter metrics
// ---------------------------------------------------------------------------

/// One recorded event: when it happened and how many chars moved.
#[derive(Debug, Clone, Copy)]
struct JitterEvent {
    at: Instant,
    chars: usize,
    kind: StreamKind,
}

/// Records arrival (provider burst) and reveal (paced UI) events so choppiness
/// can be quantified: a smooth reveal stream has low variance in chars-per-time
/// regardless of how bursty the arrivals were.
#[derive(Debug, Default)]
pub(super) struct JitterRecorder {
    arrivals: VecDeque<JitterEvent>,
    reveals: VecDeque<JitterEvent>,
}

impl JitterRecorder {
    pub(super) fn record_arrival(&mut self, kind: StreamKind, chars: usize) {
        Self::record(&mut self.arrivals, kind, chars);
    }

    pub(super) fn record_reveal(&mut self, kind: StreamKind, chars: usize) {
        Self::record(&mut self.reveals, kind, chars);
    }

    fn record(series: &mut VecDeque<JitterEvent>, kind: StreamKind, chars: usize) {
        if chars == 0 {
            return;
        }
        if series.len() >= JITTER_EVENT_CAP {
            series.pop_front();
        }
        series.push_back(JitterEvent {
            at: Instant::now(),
            chars,
            kind,
        });
    }

    pub(super) fn profile(&self) -> StreamJitterProfile {
        StreamJitterProfile {
            arrivals: SeriesStats::compute(&self.arrivals, None),
            reveals: SeriesStats::compute(&self.reveals, None),
            reasoning_arrivals: SeriesStats::compute(&self.arrivals, Some(StreamKind::Reasoning)),
            reasoning_reveals: SeriesStats::compute(&self.reveals, Some(StreamKind::Reasoning)),
            text_arrivals: SeriesStats::compute(&self.arrivals, Some(StreamKind::Text)),
            text_reveals: SeriesStats::compute(&self.reveals, Some(StreamKind::Text)),
        }
    }
}

/// Smoothness statistics for one event series. The headline number is
/// `bucket_100ms_cv`: the coefficient of variation of chars revealed per 100ms
/// bucket over the active span. Bursty (choppy) streams have a high CV; a
/// perfectly smooth drip approaches 0. Comparing `arrivals` vs `reveals` shows
/// how much smoothing the buffer added.
#[derive(Debug, Clone, Serialize)]
pub struct SeriesStats {
    pub events: usize,
    pub total_chars: usize,
    pub mean_chunk: f64,
    pub max_chunk: usize,
    pub p95_chunk: usize,
    /// Coefficient of variation (stddev/mean) of per-event chunk sizes.
    pub chunk_cv: f64,
    pub mean_gap_ms: f64,
    pub p95_gap_ms: f64,
    pub max_gap_ms: f64,
    /// Coefficient of variation of chars-per-100ms buckets across the span.
    pub bucket_100ms_cv: f64,
    pub bucket_100ms_max_chars: usize,
    pub span_ms: f64,
}

impl SeriesStats {
    fn compute(series: &VecDeque<JitterEvent>, kind: Option<StreamKind>) -> Self {
        let events: Vec<&JitterEvent> = series
            .iter()
            .filter(|e| kind.is_none_or(|k| e.kind == k))
            .collect();
        let mut stats = SeriesStats {
            events: events.len(),
            total_chars: events.iter().map(|e| e.chars).sum(),
            mean_chunk: 0.0,
            max_chunk: events.iter().map(|e| e.chars).max().unwrap_or(0),
            p95_chunk: 0,
            chunk_cv: 0.0,
            mean_gap_ms: 0.0,
            p95_gap_ms: 0.0,
            max_gap_ms: 0.0,
            bucket_100ms_cv: 0.0,
            bucket_100ms_max_chars: 0,
            span_ms: 0.0,
        };
        if events.is_empty() {
            return stats;
        }

        let chunks: Vec<f64> = events.iter().map(|e| e.chars as f64).collect();
        stats.mean_chunk = mean(&chunks);
        stats.p95_chunk = percentile_usize(events.iter().map(|e| e.chars), 0.95);
        stats.chunk_cv = coefficient_of_variation(&chunks);

        if let [first, .., last] = events.as_slice() {
            let gaps: Vec<f64> = events
                .windows(2)
                .map(|w| w[1].at.duration_since(w[0].at).as_secs_f64() * 1000.0)
                .collect();
            stats.mean_gap_ms = mean(&gaps);
            stats.p95_gap_ms = percentile_f64(&gaps, 0.95);
            stats.max_gap_ms = gaps.iter().copied().fold(0.0_f64, f64::max);

            let start = first.at;
            let span = last.at.duration_since(start);
            stats.span_ms = span.as_secs_f64() * 1000.0;
            let bucket_count = (span.as_millis() as usize / 100).max(1) + 1;
            let mut buckets = vec![0.0_f64; bucket_count];
            for e in &events {
                let idx = (e.at.duration_since(start).as_millis() as usize / 100)
                    .min(bucket_count.saturating_sub(1));
                buckets[idx] += e.chars as f64;
            }
            stats.bucket_100ms_cv = coefficient_of_variation(&buckets);
            stats.bucket_100ms_max_chars = buckets.iter().copied().fold(0.0_f64, f64::max) as usize;
        }
        stats
    }
}

/// Arrival-vs-reveal smoothness report. `reveals.bucket_100ms_cv` should be
/// substantially lower than `arrivals.bucket_100ms_cv` when pacing is working.
#[derive(Debug, Clone, Serialize)]
pub struct StreamJitterProfile {
    pub arrivals: SeriesStats,
    pub reveals: SeriesStats,
    pub reasoning_arrivals: SeriesStats,
    pub reasoning_reveals: SeriesStats,
    pub text_arrivals: SeriesStats,
    pub text_reveals: SeriesStats,
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn coefficient_of_variation(values: &[f64]) -> f64 {
    let m = mean(values);
    if m == 0.0 || values.len() < 2 {
        return 0.0;
    }
    let var = values.iter().map(|v| (v - m).powi(2)).sum::<f64>() / values.len() as f64;
    var.sqrt() / m
}

fn percentile_f64(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn percentile_usize(values: impl Iterator<Item = usize>, p: f64) -> usize {
    let mut sorted: Vec<usize> = values.collect();
    if sorted.is_empty() {
        return 0;
    }
    sorted.sort_unstable();
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}
