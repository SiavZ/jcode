// Purpose: Offer a simulated clock, recorded events, timed playback and normalized text comparison.
// Invariants: Use real time until explicitly enabled and preserve event offsets when replaying.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/test_harness.rs
// ├── crates/jcode-tui/src/tui/test_harness/bundle.rs
// ├── crates/jcode-tui/src/tui/test_harness/headless.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/test_harness.rs
// ├── crates/jcode-tui/src/tui/app/debug/presentation.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/test_harness/bundle.rs
//! TUI Test Harness
//!
//! Comprehensive testing infrastructure for autonomous TUI testing.
//! Provides deterministic clock, event replay, log bundles, and headless rendering.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::Duration;

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn read_unpoisoned<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
fn write_unpoisoned<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ============================================================================
// Deterministic Clock
// ============================================================================

/// Global test clock for deterministic timing in tests.
/// When enabled, all time queries go through this clock instead of system time.
static TEST_CLOCK: OnceLock<RwLock<TestClock>> = OnceLock::new();
static TEST_CLOCK_ENABLED: AtomicBool = AtomicBool::new(false);

/// A controllable clock for deterministic testing.
#[derive(Debug)]
pub struct TestClock {
    /// Current simulated time in milliseconds since epoch
    current_ms: AtomicU64,
}

impl TestClock {
    pub fn new() -> Self {
        Self {
            current_ms: AtomicU64::new(0),
        }
    }

    /// Get the simulated current time in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.current_ms.load(Ordering::SeqCst)
    }

    /// Advance the clock by the given duration.
    pub fn advance(&self, duration: Duration) {
        let ms = duration.as_millis() as u64;
        self.current_ms.fetch_add(ms, Ordering::SeqCst);
    }

    /// Set the clock to a specific time.
    pub fn set(&self, ms: u64) {
        self.current_ms.store(ms, Ordering::SeqCst);
    }

    /// Get a simulated Instant relative to base.
    pub fn instant(&self) -> SimulatedInstant {
        SimulatedInstant {
            offset_ms: self.now_ms(),
        }
    }
}

impl Default for TestClock {
    fn default() -> Self {
        Self::new()
    }
}

/// A simulated Instant for deterministic timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimulatedInstant {
    offset_ms: u64,
}

impl SimulatedInstant {
    pub fn elapsed(&self) -> Duration {
        let now = get_test_clock()
            .map(|c| read_unpoisoned(c).now_ms())
            .unwrap_or(0);
        Duration::from_millis(now.saturating_sub(self.offset_ms))
    }

    pub fn duration_since(&self, earlier: SimulatedInstant) -> Duration {
        Duration::from_millis(self.offset_ms.saturating_sub(earlier.offset_ms))
    }
}

/// Enable the test clock for deterministic timing.
pub fn enable_test_clock() {
    TEST_CLOCK.get_or_init(|| RwLock::new(TestClock::new()));
    TEST_CLOCK_ENABLED.store(true, Ordering::SeqCst);
}

/// Disable the test clock (return to system time).
pub fn disable_test_clock() {
    TEST_CLOCK_ENABLED.store(false, Ordering::SeqCst);
}

/// Check if test clock is enabled.
pub fn is_test_clock_enabled() -> bool {
    TEST_CLOCK_ENABLED.load(Ordering::SeqCst)
}

/// Get the test clock if enabled.
pub fn get_test_clock() -> Option<&'static RwLock<TestClock>> {
    if is_test_clock_enabled() {
        TEST_CLOCK.get()
    } else {
        None
    }
}

/// Advance the test clock by the given duration.
pub fn advance_clock(duration: Duration) {
    if let Some(clock) = get_test_clock() {
        read_unpoisoned(clock).advance(duration);
    }
}

/// Get current time (uses test clock if enabled, otherwise system time).
pub fn now_ms() -> u64 {
    if let Some(clock) = get_test_clock() {
        read_unpoisoned(clock).now_ms()
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }
}

// ============================================================================
// Event Recording & Replay
// ============================================================================

/// Global event recorder.
static EVENT_RECORDER: OnceLock<Mutex<EventRecorder>> = OnceLock::new();

/// Types of events that can be recorded/replayed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "data")]
pub enum TestEvent {
    /// Key press event
    Key {
        code: String,
        modifiers: Vec<String>,
    },
    /// Mouse event (click, scroll)
    Mouse { kind: String, x: u16, y: u16 },
    /// Terminal resize
    Resize { width: u16, height: u16 },
    /// Paste event
    Paste { text: String },
    /// Focus change
    Focus { gained: bool },
    /// Debug command injected
    DebugCommand { command: String },
    /// Message submitted
    MessageSubmit { content: String },
    /// Wait/delay marker
    Wait { ms: u64 },
    /// Checkpoint marker (for assertions)
    Checkpoint { name: String },
}

/// A recorded event with timestamp.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedEvent {
    /// Time offset from recording start (ms)
    pub offset_ms: u64,
    /// The event that occurred
    pub event: TestEvent,
}

/// Event recorder for capturing test sequences.
#[derive(Debug, Serialize, Deserialize)]
pub struct EventRecorder {
    events: Vec<RecordedEvent>,
    start_time: Option<u64>,
    is_recording: bool,
}

impl EventRecorder {
    pub fn new() -> Self {
        Self {
            events: Vec::new(),
            start_time: None,
            is_recording: false,
        }
    }

    /// Start recording events.
    pub fn start(&mut self) {
        self.events.clear();
        self.start_time = Some(now_ms());
        self.is_recording = true;
    }

    /// Stop recording events.
    pub fn stop(&mut self) {
        self.is_recording = false;
    }

    /// Record an event.
    pub fn record(&mut self, event: TestEvent) {
        if !self.is_recording {
            return;
        }
        let start = self.start_time.unwrap_or_else(now_ms);
        let offset_ms = now_ms().saturating_sub(start);
        self.events.push(RecordedEvent { offset_ms, event });
    }

    /// Get all recorded events.
    pub fn events(&self) -> &[RecordedEvent] {
        &self.events
    }

    /// Export events to JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.events).unwrap_or_else(|_| "[]".to_string())
    }

    /// Import events from JSON.
    pub fn from_json(json: &str) -> Result<Vec<RecordedEvent>, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Check if recording.
    pub fn is_recording(&self) -> bool {
        self.is_recording
    }
}

impl Default for EventRecorder {
    fn default() -> Self {
        Self::new()
    }
}

/// Get or initialize the global event recorder.
pub fn get_event_recorder() -> &'static Mutex<EventRecorder> {
    EVENT_RECORDER.get_or_init(|| Mutex::new(EventRecorder::new()))
}

/// Start global event recording.
pub fn start_recording() {
    lock_unpoisoned(get_event_recorder()).start();
}

/// Stop global event recording.
pub fn stop_recording() {
    lock_unpoisoned(get_event_recorder()).stop();
}

/// Record an event globally.
pub fn record_event(event: TestEvent) {
    lock_unpoisoned(get_event_recorder()).record(event);
}

/// Get recorded events as JSON.
pub fn get_recorded_events_json() -> String {
    lock_unpoisoned(get_event_recorder()).to_json()
}

/// Event player for replaying recorded sequences.
#[derive(Debug)]
pub struct EventPlayer {
    events: VecDeque<RecordedEvent>,
    start_time: Option<u64>,
}

impl EventPlayer {
    /// Create a new player from recorded events.
    pub fn new(events: Vec<RecordedEvent>) -> Self {
        Self {
            events: events.into_iter().collect(),
            start_time: None,
        }
    }

    /// Load events from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let events = EventRecorder::from_json(json)?;
        Ok(Self::new(events))
    }

    /// Start playback.
    pub fn start(&mut self) {
        self.start_time = Some(now_ms());
    }

    /// Get the next event if it's time to play it.
    /// Returns None if no event is ready or playback hasn't started.
    pub fn next_event(&mut self) -> Option<TestEvent> {
        let start = self.start_time?;
        let elapsed = now_ms().saturating_sub(start);

        if let Some(next) = self.events.front()
            && next.offset_ms <= elapsed
        {
            return self.events.pop_front().map(|e| e.event);
        }
        None
    }

    /// Check if playback is complete.
    pub fn is_complete(&self) -> bool {
        self.events.is_empty()
    }

    /// Get remaining event count.
    pub fn remaining(&self) -> usize {
        self.events.len()
    }
}

mod bundle;
pub use bundle::*;
mod headless;
pub use headless::*;

// ============================================================================
// Utility Functions
// ============================================================================

/// Strip ANSI escape codes from text.
pub fn strip_ansi(s: &str) -> String {
    // Simple regex-free ANSI stripper
    let mut result = String::new();
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Skip escape sequence
            if chars.peek() == Some(&'[') {
                chars.next(); // consume '['
                // Skip until we hit a letter
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            result.push(c);
        }
    }

    result
}

/// Compare two strings ignoring whitespace differences.
pub fn strings_equal_normalized(a: &str, b: &str) -> bool {
    let normalize = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    normalize(a) == normalize(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clock_advance() {
        enable_test_clock();
        let clock = get_test_clock().unwrap();
        write_unpoisoned(clock).set(0);

        assert_eq!(now_ms(), 0);
        advance_clock(Duration::from_secs(1));
        assert_eq!(now_ms(), 1000);

        disable_test_clock();
    }

    #[test]
    fn test_event_recording() {
        let mut recorder = EventRecorder::new();
        recorder.start();

        recorder.record(TestEvent::Key {
            code: "a".to_string(),
            modifiers: vec![],
        });
        recorder.record(TestEvent::Key {
            code: "b".to_string(),
            modifiers: vec!["ctrl".to_string()],
        });

        recorder.stop();

        assert_eq!(recorder.events().len(), 2);
    }

    #[test]
    fn test_headless_buffer() {
        let mut buffer = HeadlessBuffer::new(80, 24);
        buffer.set(
            0,
            0,
            Cell {
                char: 'H',
                ..Default::default()
            },
        );
        buffer.set(
            1,
            0,
            Cell {
                char: 'i',
                ..Default::default()
            },
        );

        assert!(buffer.contains_text("Hi"));
        assert!(!buffer.contains_text("Hello"));
    }

    #[test]
    fn test_strip_ansi() {
        let input = "\x1b[32mgreen\x1b[0m text";
        assert_eq!(strip_ansi(input), "green text");
    }
}
