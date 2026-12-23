// Purpose: Dispatch Handterm math or queue missing TeX images and remember copy sources and failures.
// Invariants: Deduplicate pending work, batch wakeups and keep blocking TeX commands off the draw thread.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: mdwright-latex [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// └── crates/jcode-tui/src/tui/ui_viewport/images.rs
use ratatui::prelude::{Line, Modifier, Span, Style};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex, OnceLock, mpsc};

use crate::latex_toolchain::*;

static LOG_HOOK: LazyLock<Mutex<fn(&str)>> = LazyLock::new(|| Mutex::new(|_| {}));
static REPORTED_ERRORS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
const COPY_SOURCE_CACHE_LIMIT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LatexCopySource {
    pub source: String,
    pub display: bool,
}

#[derive(Default)]
struct CopySourceCache {
    entries: HashMap<u64, LatexCopySource>,
    order: VecDeque<u64>,
}

static COPY_SOURCES: LazyLock<Mutex<CopySourceCache>> =
    LazyLock::new(|| Mutex::new(CopySourceCache::default()));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandtermNativeLatex {
    pub source: String,
    pub display: bool,
    pub rows: u16,
    pub cols: u16,
}

#[derive(Default)]
struct HandtermNativeLatexCache {
    entries: HashMap<u64, HandtermNativeLatex>,
    order: VecDeque<u64>,
}

static HANDTERM_NATIVE_LATEX: LazyLock<Mutex<HandtermNativeLatexCache>> =
    LazyLock::new(|| Mutex::new(HandtermNativeLatexCache::default()));

/// Negative cache for LaTeX snippets whose render already failed.
///
/// `render_latex_image` runs synchronously on the draw path, so without this a
/// snippet that fails (or times out after `COMMAND_TIMEOUT`) respawns
/// latex/pdflatex on every redraw, chaining hundreds of processes and freezing
/// the TUI for minutes (see #563).
const FAILED_RENDER_CACHE_LIMIT: usize = 4096;

#[derive(Default)]
struct FailedRenderCache {
    entries: HashMap<u64, String>,
    order: VecDeque<u64>,
}

static FAILED_RENDERS: LazyLock<Mutex<FailedRenderCache>> =
    LazyLock::new(|| Mutex::new(FailedRenderCache::default()));

/// Outcome of a LaTeX image render request issued from the draw path.
pub(super) enum LatexImageOutcome {
    /// Rendered lines are ready (the artifact was already cached on disk).
    Ready(Vec<Line<'static>>),
    /// A background render was queued; the caller should emit a placeholder
    /// and re-render once the deferred render epoch advances.
    Pending,
    /// Rendering is impossible or already known to fail for this snippet.
    Failed(String),
}

/// LaTeX snippets whose background render is currently queued or running,
/// keyed by `cache_key`. Prevents re-queueing the same formula on every frame.
static PENDING_RENDERS: LazyLock<Mutex<HashSet<u64>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct DeferredLatexTask {
    source: String,
    display: bool,
    dpi: u16,
    key: u64,
}

static DEFERRED_TX: OnceLock<mpsc::Sender<DeferredLatexTask>> = OnceLock::new();

fn deferred_sender() -> &'static mpsc::Sender<DeferredLatexTask> {
    DEFERRED_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<DeferredLatexTask>();
        // A failure to spawn leaves the receiver dropped, so `send` fails and
        // callers fall back to reporting the error rather than blocking.
        if let Ok(worker) = std::thread::Builder::new()
            .name("jcode-latex-deferred".to_string())
            .spawn(move || deferred_worker(rx))
        {
            drop(worker); // Detach the worker.
        }
        tx
    })
}

fn deferred_worker(rx: mpsc::Receiver<DeferredLatexTask>) {
    deferred_worker_with(
        rx,
        render_latex_task,
        super::mermaid::notify_deferred_render_completed,
    );
}

fn deferred_worker_with<T>(
    rx: mpsc::Receiver<T>,
    mut render: impl FnMut(T),
    mut notify: impl FnMut(),
) {
    loop {
        let Ok(task) = rx.recv() else {
            return;
        };
        render(task);
        // Reuse the deferred-render epoch so every markdown/body cache layer
        // that already invalidates on completed mermaid renders also picks up
        // completed formulas. Drain tasks queued while this one rendered
        // first, and bump once for the whole batch: each bump invalidates
        // prepared-body caches, so N queued formulas must not force N full
        // transcript rebuilds in quick succession.
        // Bound each batch so a continuously replenished queue still wakes the UI.
        for next in rx.try_iter().take(31) {
            render(next);
        }
        notify();
    }
}

fn render_latex_task(task: DeferredLatexTask) {
    let toolchain = Toolchain::from_environment();
    if let Err(error) = render_artifact(&task.source, task.display, task.dpi, &toolchain) {
        remember_render_failure(task.key, &error);
        report_error(&error);
    }
    if let Ok(mut pending) = PENDING_RENDERS.lock() {
        pending.remove(&task.key);
    }
}

/// Queue a background render for `key`, returning false when the toolchain
/// worker is unavailable.
fn enqueue_render(source: &str, display: bool, dpi: u16, key: u64) -> bool {
    match PENDING_RENDERS.lock() {
        Ok(mut pending) => {
            if !pending.insert(key) {
                return true;
            }
        }
        Err(_) => return false,
    }
    let task = DeferredLatexTask {
        source: source.to_string(),
        display,
        dpi,
        key,
    };
    if deferred_sender().send(task).is_err() {
        if let Ok(mut pending) = PENDING_RENDERS.lock() {
            pending.remove(&key);
        }
        return false;
    }
    true
}

/// Lock the failure cache, recovering from poisoning.
///
/// A panic while holding this lock leaves only cache bookkeeping inconsistent,
/// never user data, so recovering the guard is strictly better than silently
/// disabling the cache (which would restore the #563 respawn loop).
fn failed_renders() -> std::sync::MutexGuard<'static, FailedRenderCache> {
    FAILED_RENDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn cached_render_failure(key: u64) -> Option<String> {
    failed_renders().entries.get(&key).cloned()
}

fn remember_render_failure(key: u64, error: &str) {
    let mut cache = failed_renders();
    if cache.entries.insert(key, error.to_string()).is_none() {
        cache.order.push_back(key);
    }
    while cache.order.len() > FAILED_RENDER_CACHE_LIMIT {
        if let Some(oldest) = cache.order.pop_front() {
            cache.entries.remove(&oldest);
        }
    }
}

/// Test hook: forget remembered failures so a retry actually re-renders.
#[cfg(test)]
pub(super) fn reset_failed_render_cache() {
    let mut cache = failed_renders();
    cache.entries.clear();
    cache.order.clear();
}

#[cfg(test)]
thread_local! {
    static TEST_HANDTERM_NATIVE_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    static TEST_RENDER_ATTEMPTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn reset_test_render_attempts() {
    TEST_RENDER_ATTEMPTS.with(|attempts| attempts.set(0));
}

#[cfg(test)]
pub(super) fn test_render_attempts() -> u64 {
    TEST_RENDER_ATTEMPTS.with(std::cell::Cell::get)
}

pub fn set_latex_log_hook(hook: fn(&str)) {
    if let Ok(mut current) = LOG_HOOK.lock() {
        *current = hook;
    }
}

pub(crate) fn report_error(error: &str) {
    if should_report_error(error)
        && let Ok(hook) = LOG_HOOK.lock()
    {
        hook(error);
    }
}

fn should_report_error(error: &str) -> bool {
    REPORTED_ERRORS
        .lock()
        .map(|mut reported| reported.insert(error.to_string()))
        .unwrap_or(false)
}

pub fn error_is_missing_toolchain(error: &str) -> bool {
    error == TOOLCHAIN_MISSING_ERROR
        || (error.contains("start latex:")
            && (error.contains("No such file or directory") || error.contains("program not found")))
}

fn handterm_terminal_name(term_program: Option<&str>) -> bool {
    term_program.is_some_and(|value| value.eq_ignore_ascii_case("handterm"))
}

fn handterm_native_latex_available() -> bool {
    #[cfg(test)]
    if let Some(enabled) = TEST_HANDTERM_NATIVE_OVERRIDE.with(std::cell::Cell::get) {
        return enabled;
    }

    handterm_terminal_name(
        jcode_env::var_os("TERM_PROGRAM")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
    )
}

#[cfg(test)]
pub(super) fn with_handterm_native_latex_override<T>(enabled: bool, f: impl FnOnce() -> T) -> T {
    TEST_HANDTERM_NATIVE_OVERRIDE.with(|override_value| {
        let previous = override_value.replace(Some(enabled));
        struct ResetOverride<'a> {
            value: &'a std::cell::Cell<Option<bool>>,
            previous: Option<bool>,
        }

        impl Drop for ResetOverride<'_> {
            fn drop(&mut self) {
                self.value.set(self.previous);
            }
        }

        let _reset = ResetOverride {
            value: override_value,
            previous,
        };
        f()
    })
}

pub fn encode_handterm_latex_apc(source: &str) -> Option<String> {
    if source.bytes().any(|byte| matches!(byte, 0x07 | 0x1b)) {
        return None;
    }
    Some(format!("\x1b_L;{source}\x1b\\"))
}

pub fn handterm_native_latex_for_hash(hash: u64) -> Option<HandtermNativeLatex> {
    HANDTERM_NATIVE_LATEX
        .lock()
        .map_or(None, |cache| cache.entries.get(&hash).cloned())
}

pub(super) fn render_handterm_native_latex(
    source: &str,
    display: bool,
    max_width: Option<usize>,
) -> Option<Vec<Line<'static>>> {
    if !handterm_native_latex_available() || validate_source(source).is_err() {
        return None;
    }
    encode_handterm_latex_apc(source)?;

    // Use the same library and version as Handterm so the placeholder geometry
    // exactly matches the native APC result. Unsupported expressions retain the
    // existing image/Unicode fallback instead of risking a mismatched region.
    let Ok(rendered) = mdwright_latex::render_unicode_math(source) else {
        return None;
    };
    let rows = rendered.lines().len().max(1);
    let cols = rendered.width().max(1);
    let width_limit = max_width
        .unwrap_or(u16::MAX as usize)
        .min(u16::MAX as usize);
    if rows > u16::MAX as usize || cols > width_limit {
        return None;
    }
    let rows = rows as u16;
    let cols = cols as u16;

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    "handterm-native-latex-v1".hash(&mut hasher);
    source.hash(&mut hasher);
    display.hash(&mut hasher);
    rows.hash(&mut hasher);
    cols.hash(&mut hasher);
    let hash = hasher.finish();

    register_copy_source(hash, source, display);
    if let Ok(mut cache) = HANDTERM_NATIVE_LATEX.lock() {
        if cache.entries.contains_key(&hash) {
            cache.order.retain(|entry| *entry != hash);
        }
        cache.entries.insert(
            hash,
            HandtermNativeLatex {
                source: source.to_string(),
                display,
                rows,
                cols,
            },
        );
        cache.order.push_back(hash);
        while cache.order.len() > COPY_SOURCE_CACHE_LIMIT {
            if let Some(oldest) = cache.order.pop_front() {
                cache.entries.remove(&oldest);
            }
        }
    }

    let mut lines = vec![Line::from(Span::styled(
        "  math",
        Style::default().add_modifier(Modifier::DIM),
    ))];
    lines.extend(super::mermaid::inline_image_placeholder_lines(
        hash, rows, cols,
    ));
    Some(lines)
}

pub(super) fn render_latex_image(
    source: &str,
    display: bool,
    max_width: Option<usize>,
) -> LatexImageOutcome {
    #[cfg(test)]
    TEST_RENDER_ATTEMPTS.with(|attempts| attempts.set(attempts.get().saturating_add(1)));
    if !super::mermaid::image_protocol_available() {
        return LatexImageOutcome::Failed("terminal image protocol unavailable".to_string());
    }
    let dpi = render_dpi(super::mermaid::get_font_size());
    let failure_key = cache_key(source, display, dpi);
    // Never re-run the toolchain for a snippet that already failed at this
    // geometry (see #563).
    if let Some(error) = cached_render_failure(failure_key) {
        return LatexImageOutcome::Failed(error);
    }
    // The TeX toolchain can block for seconds (missing formats, timeouts), and
    // this runs on the synchronous draw path, which also serves keyboard input
    // and interrupt handling. Only consume an already-cached artifact here;
    // anything else is queued onto the background worker (see #735).
    let artifact = match cached_artifact(source, display, dpi) {
        Ok(artifact) => artifact,
        Err(_) => {
            // Previously cached artifacts stay usable, but never queue work
            // that cannot succeed without a TeX toolchain.
            if toolchain_missing() {
                return LatexImageOutcome::Failed(TOOLCHAIN_MISSING_ERROR.to_string());
            }
            if enqueue_render(source, display, dpi, failure_key) {
                return LatexImageOutcome::Pending;
            }
            return LatexImageOutcome::Failed("LaTeX render worker unavailable".to_string());
        }
    };
    let hash =
        super::mermaid::register_external_image(&artifact.path, artifact.width, artifact.height);
    register_copy_source(hash, source, display);
    let mut lines = super::mermaid::result_to_lines(
        super::mermaid::RenderResult::Image {
            hash,
            path: artifact.path,
            width: artifact.width,
            height: artifact.height,
        },
        max_width,
    );
    // Keep a real text row above the image. It gives copy badges a stable host
    // instead of placing them on the invisible marker row that the viewport
    // deliberately clears before drawing terminal graphics.
    lines.insert(
        0,
        Line::from(Span::styled(
            "  math",
            Style::default().add_modifier(Modifier::DIM),
        )),
    );
    LatexImageOutcome::Ready(lines)
}

fn register_copy_source(hash: u64, source: &str, display: bool) {
    let Ok(mut cache) = COPY_SOURCES.lock() else {
        return;
    };
    if cache.entries.contains_key(&hash) {
        cache.order.retain(|entry| *entry != hash);
    }
    cache.entries.insert(
        hash,
        LatexCopySource {
            source: source.trim().to_string(),
            display,
        },
    );
    cache.order.push_back(hash);
    while cache.order.len() > COPY_SOURCE_CACHE_LIMIT {
        if let Some(oldest) = cache.order.pop_front() {
            cache.entries.remove(&oldest);
        }
    }
}

pub(super) fn copy_source_for_placeholder(line: &Line<'_>) -> Option<LatexCopySource> {
    let hash = super::mermaid::parse_inline_image_placeholder(line)
        .map(|(hash, _, _)| hash)
        .or_else(|| super::mermaid::parse_image_placeholder(line))?;
    COPY_SOURCES
        .lock()
        .map_or(None, |cache| cache.entries.get(&hash).cloned())
}

pub(super) fn copy_text(source: &LatexCopySource) -> String {
    if source.display {
        format!("$$\n{}\n$$", source.source)
    } else {
        format!("${}$", source.source)
    }
}

#[cfg(test)]
#[path = "markdown_latex_image_tests.rs"]
mod tests;
