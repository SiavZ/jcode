// Purpose: Route crossterm input around runtime background reports and schedule theme refreshes.
// Invariants: Share one report parser between sync and async drains. Re-arm timers after processing input and replay genuine keys.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/focus_carryover.rs
// ├── crates/jcode-tui/src/tui/terminal_events/background.rs
// ├── crates/jcode-tui/src/tui/terminal_events/report.rs
// ├── crates/jcode-tui/src/tui/terminal_events/tests.rs
// ├── crates/jcode-tui/src/tui/terminal_events_pty_tests.rs
// ├── crates/jcode-tui/src/tui/theme_detect.rs
// ├── external: crossterm [runtime]
// ├── external: futures [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events/tests.rs
// └── crates/jcode-tui/src/tui/terminal_events_pty_tests.rs
//! Startup and runtime terminal-background queries using the crossterm reader.
//!
//! Never run colorsaurus once an event reader exists: two stdin readers race
//! and a color report can become composer input. Crossterm 0.29 decodes OSC
//! reports as Alt+] / ordinary characters / Alt+\\ (or Ctrl+G). Intercept them
//! before *any* picker, shortcut, or composer sees them. The async reader and
//! synchronous burst drains share this filter, just like crossterm's reader.

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use futures::Stream;
use jcode_tui_style::ThemeMode;
use std::collections::VecDeque;
use std::future::Future;
use std::io::{self, Write};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

const QUERY_INTERVAL: Duration = Duration::from_secs(5);
/// Query cadence once the terminal reported FocusLost. Regaining focus queries
/// immediately, so a background pane only needs an occasional refresh. Dozens
/// of parked clients each asking the terminal every five seconds also woke the
/// terminal emulator for every one of them.
const UNFOCUSED_QUERY_INTERVAL: Duration = Duration::from_secs(60);
/// A client with no user input for this long is treated like a background
/// pane for query cadence. Focus reports alone are not enough: a terminal may
/// not send them, and a client that missed FocusLost believes it is focused
/// forever. Each query also costs a reply that wakes the input thread and the
/// event loop, which measured about one wakeup a second per parked client.
const INPUT_IDLE_AFTER: Duration = Duration::from_secs(60);
/// How often to re-check whether runtime queries became enabled (config
/// change) when nothing else needs the timer.
const DISABLED_RECHECK_INTERVAL: Duration = Duration::from_secs(60);
const PREFIX_TIMEOUT: Duration = Duration::from_millis(250);
const REPORT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_REPORT_LEN: usize = 40;

static THEME_REDRAW_PENDING: AtomicBool = AtomicBool::new(false);

pub(super) fn theme_redraw_pending() -> bool {
    THEME_REDRAW_PENDING.load(Ordering::Relaxed)
}

pub(super) fn take_theme_redraw() -> bool {
    THEME_REDRAW_PENDING.swap(false, Ordering::Relaxed)
}

#[derive(Default)]
struct ColorReports {
    held: Vec<Event>,
    body: String,
    started: Option<Instant>,
    ready: VecDeque<Event>,
    mode: Option<ThemeMode>,
    expecting_until: Option<Instant>,
    split_escape: bool,
}

impl ColorReports {
    fn recognized(&self) -> bool {
        self.body.starts_with("11;rgb:") || self.body.starts_with("11;rgba:")
    }

    fn reset(&mut self, replay: bool) {
        if replay {
            self.ready.extend(self.held.drain(..));
        } else {
            self.held.clear();
        }
        self.body.clear();
        self.started = None;
        self.split_escape = false;
    }

    /// When the in-flight report (if any) must be expired.
    fn deadline(&self) -> Option<Instant> {
        let timeout = if self.recognized() {
            REPORT_TIMEOUT
        } else {
            PREFIX_TIMEOUT
        };
        self.started.map(|started| started + timeout)
    }

    fn expire(&mut self, now: Instant) {
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            // Replay an ordinary Alt+] chord, but never replay half a report.
            self.reset(!self.recognized());
        }
    }

    fn push(&mut self, event: Event, now: Instant) {
        self.expire(now);
        let Event::Key(key) = &event else {
            if !self.recognized() {
                self.reset(true);
            }
            self.ready.push_back(event);
            return;
        };
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            self.ready.push_back(event);
            return;
        }
        // A read ending exactly after ESC makes crossterm emit a bare Escape
        // key rather than an Alt chord. Reassemble only an expected query's
        // introducer, or the terminator of a report already being consumed.
        if self.split_escape {
            let plain = key.modifiers.is_empty();
            if self.body.is_empty() && key.code == KeyCode::Char(']') && plain {
                self.split_escape = false;
                self.held.push(event);
                return;
            }
            if self.recognized() && key.code == KeyCode::Char('\\') && plain {
                self.mode = parse_background_report(&self.body);
                self.expecting_until = None;
                self.reset(false);
                return;
            }
            if self.recognized() {
                let escape = self.held.pop();
                self.reset(false);
                if let Some(escape) = escape {
                    self.ready.push_back(escape);
                }
            } else {
                self.reset(true);
            }
        }
        if key.code == KeyCode::Esc
            && key.modifiers.is_empty()
            && (self.recognized()
                || (self.started.is_none()
                    && self.expecting_until.is_some_and(|until| now < until)))
        {
            self.started.get_or_insert(now);
            self.split_escape = true;
            self.held.push(event);
            return;
        }
        if key.code == KeyCode::Char(']') && key.modifiers == KeyModifiers::ALT {
            self.reset(!self.recognized());
            self.started = Some(now);
            self.held.push(event);
            return;
        }
        if self.started.is_none() {
            self.ready.push_back(event);
            return;
        }
        let terminator = (key.code == KeyCode::Char('\\') && key.modifiers == KeyModifiers::ALT)
            || (key.code == KeyCode::Char('g') && key.modifiers == KeyModifiers::CONTROL);
        if terminator && self.recognized() {
            self.mode = parse_background_report(&self.body);
            self.expecting_until = None;
            self.reset(false);
            return;
        }
        if let KeyCode::Char(ch) = key.code
            && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
            && ch.is_ascii()
        {
            self.body.push(ch);
            self.held.push(event);
            let prefix = "11;rgb:".starts_with(&self.body) || "11;rgba:".starts_with(&self.body);
            if self.body.len() > MAX_REPORT_LEN || (!prefix && !self.recognized()) {
                self.reset(!self.recognized());
            }
        } else {
            self.reset(!self.recognized());
            self.ready.push_back(event);
        }
    }
}

mod report;
use report::parse_background_report;

#[derive(Default)]
struct RuntimeTheme {
    reports: ColorReports,
    last_query: Option<Instant>,
    cache_query_at: Option<Instant>,
    /// Result of the last `runtime_queries_enabled` check, so computing the
    /// next wake does not repeat its isatty/env probes on every poll.
    queries_enabled: bool,
    /// True once the terminal reported FocusLost. Terminals without focus
    /// reporting never send it, so they keep the focused cadence.
    unfocused: bool,
    /// When the last user event was delivered. Color reports never count.
    last_input: Option<Instant>,
}

impl RuntimeTheme {
    fn push_event(&mut self, event: Event) {
        let now = Instant::now();
        self.note_focus(&event);
        if event == Event::FocusGained {
            query_if_due(self, now, true);
        }
        self.reports.push(event, now);
    }

    /// Stop at the first input or complete reply. Neither is removed from
    /// the filter here, so priming the first frame never consumes a key.
    fn read_available(&mut self) -> io::Result<()> {
        for _ in 0..64 {
            if !self.reports.ready.is_empty()
                || self.reports.mode.is_some()
                || !crossterm::event::poll(Duration::ZERO)?
            {
                break;
            }
            self.push_event(crossterm::event::read()?);
        }
        Ok(())
    }

    fn apply_background(&mut self) -> bool {
        if let Some(mode) = self.reports.mode.take()
            && super::theme_detect::auto_theme_enabled()
            && mode != jcode_tui_style::theme_mode()
        {
            jcode_tui_style::set_theme_mode(mode);
            return true;
        }
        false
    }

    fn note_focus(&mut self, event: &Event) {
        match event {
            Event::FocusGained => self.unfocused = false,
            Event::FocusLost => self.unfocused = true,
            _ => {}
        }
    }

    fn note_input(&mut self, event: &Event, now: Instant) {
        if *event != Event::FocusLost {
            self.last_input = Some(now);
        }
    }

    fn timer_query_interval(&self, now: Instant) -> Duration {
        let input_idle = self
            .last_input
            .is_none_or(|at| now.saturating_duration_since(at) >= INPUT_IDLE_AFTER);
        if self.unfocused || input_idle {
            UNFOCUSED_QUERY_INTERVAL
        } else {
            QUERY_INTERVAL
        }
    }

    /// Earliest instant the timer has work to do: expire a held report, read
    /// the tmux cache, or send the next periodic query. An idle client used to
    /// tick every 250ms forever just in case one of these was pending.
    fn next_wake(&self, now: Instant) -> Instant {
        let mut at = now + DISABLED_RECHECK_INTERVAL;
        if let Some(deadline) = self.reports.deadline() {
            at = at.min(deadline);
        }
        if let Some(cache_query_at) = self.cache_query_at {
            at = at.min(cache_query_at);
        }
        if self.queries_enabled {
            at = at.min(
                self.last_query
                    .map_or(now, |last| last + self.timer_query_interval(now)),
            );
        }
        at
    }
}

fn runtime() -> &'static Mutex<RuntimeTheme> {
    static RUNTIME: OnceLock<Mutex<RuntimeTheme>> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Mutex::new(RuntimeTheme {
            // A re-executed background client stays on the slow query cadence.
            unfocused: !crate::tui::focus_carryover::initial_focus(),
            ..RuntimeTheme::default()
        })
    })
}

mod background;
use background::{background_query, tmux_passthrough_enabled};

/// Overlap the OSC round trip with app setup, never a separate stdin reader.
pub(super) fn request_initial_theme() {
    if !super::theme_detect::runtime_queries_enabled() {
        return;
    }
    let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
    let now = Instant::now();
    // Ask tmux for its cached color now. Leave the live passthrough check
    // (which may launch a subprocess) to the regular event loop.
    if !super::inside_tmux() {
        state.last_query = Some(now);
    }
    write_background_query(&mut state, now, false);
}

fn query_if_due(state: &mut RuntimeTheme, now: Instant, focused: bool) {
    state.queries_enabled = super::theme_detect::runtime_queries_enabled();
    if !state.queries_enabled {
        return;
    }
    if state.cache_query_at.is_some_and(|at| now >= at) {
        state.cache_query_at = None;
        // tmux consumes outer-terminal color replies to update its cache.
        // Read that refreshed cache on the next timer tick, without blocking
        // the input stream or competing for stdin.
        write_background_query(state, now, false);
        return;
    }
    let interval = if focused {
        Duration::from_secs(1)
    } else {
        state.timer_query_interval(now)
    };
    if state
        .last_query
        .is_some_and(|last| now.duration_since(last) < interval)
    {
        return;
    }
    state.last_query = Some(now);
    let passthrough = tmux_passthrough_enabled();
    if passthrough {
        state.cache_query_at = Some(now + PREFIX_TIMEOUT);
    }
    write_background_query(state, now, passthrough);
}

fn write_background_query(state: &mut RuntimeTheme, now: Instant, passthrough: bool) {
    // Query only the background. No stdin read and no blocking response wait.
    let query = background_query(passthrough);
    let mut stdout = io::stdout().lock();
    if stdout
        .write_all(query)
        .and_then(|()| stdout.flush())
        .is_ok()
    {
        state.reports.expecting_until = Some(now + REPORT_TIMEOUT);
    }
}

fn take_event(state: &mut RuntimeTheme) -> Option<Event> {
    if state.apply_background() {
        THEME_REDRAW_PENDING.store(true, Ordering::Relaxed);
        // Reuse the existing resize invalidation/redraw path without inventing
        // a keypress or changing focus state. The actual dimensions stay intact.
        if let Ok((width, height)) = crossterm::terminal::size() {
            return Some(Event::Resize(width, height));
        }
    }
    let event = state.reports.ready.pop_front()?;
    state.note_input(&event, Instant::now());
    Some(event)
}

/// Nonblocking burst drain with the same report filter as [`EventStream`].
/// Returning None means there is currently no user event, even if report bytes
/// were consumed. The async reader will deliver any remaining report/replay.
pub(super) fn try_read() -> io::Result<Option<Event>> {
    let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
    state.read_available()?;
    Ok(take_event(&mut state))
}

/// Crossterm's event stream, with nonblocking periodic OSC 11 queries and report
/// filtering. The timer is polled even during LLM output and tool execution.
pub(super) struct EventStream {
    inner: crossterm::event::EventStream,
    tick: Pin<Box<tokio::time::Sleep>>,
    /// Deadline `tick` is currently armed for.
    armed: Instant,
}

impl EventStream {
    pub(super) fn new() -> Self {
        // Use a prompt reply for the first frame without delaying a silent
        // terminal. A partial reply or queued paste stays in the same filter.
        let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
        if state.reports.expecting_until.is_some() {
            if let Err(error) = state.read_available() {
                crate::logging::debug(&format!("Initial terminal event poll failed: {error}"));
            }
            state.apply_background();
        }
        drop(state);
        Self {
            inner: crossterm::event::EventStream::new(),
            tick: Box::pin(tokio::time::sleep(Duration::ZERO)),
            armed: Instant::now(),
        }
    }

    /// Arm the timer for the next instant it has work. `fired` re-arms
    /// unconditionally. Otherwise the timer only moves earlier (a report just
    /// started being held), so an armed deadline is not reset on every poll.
    fn rearm(&mut self, state: &RuntimeTheme, fired: bool, cx: &mut Context<'_>) {
        let now = Instant::now();
        let want = state.next_wake(now);
        if !fired && want >= self.armed {
            return;
        }
        self.armed = want;
        self.tick
            .as_mut()
            .reset(tokio::time::Instant::from_std(want));
        if self.tick.as_mut().poll(cx).is_ready() {
            cx.waker().wake_by_ref();
        }
    }

    fn poll_events(
        &mut self,
        state: &mut RuntimeTheme,
        cx: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Event>>> {
        if let Some(event) = take_event(state) {
            return Poll::Ready(Some(Ok(event)));
        }
        // Bound the work per poll while draining the key-shaped color report.
        for _ in 0..64 {
            match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(event))) => {
                    state.push_event(event);
                    if let Some(event) = take_event(state) {
                        return Poll::Ready(Some(Ok(event)));
                    }
                }
                other => return other,
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

impl Stream for EventStream {
    type Item = io::Result<Event>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
        // Poll the timer first so a continuously-ready stream of input cannot
        // starve a theme refresh. It only writes a tiny query every five seconds.
        let fired = this.tick.as_mut().poll(cx).is_ready();
        if fired {
            let now = Instant::now();
            state.reports.expire(now);
            query_if_due(&mut state, now, false);
        }
        let result = this.poll_events(&mut state, cx);
        // Arm after draining input: a report that just started being held needs
        // its expiry timer, and a query just sent moves the next one out.
        this.rearm(&state, fired, cx);
        result
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
#[path = "terminal_events_pty_tests.rs"]
mod pty_tests;
