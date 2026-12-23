// Purpose: Initialize terminal image capabilities, measure font cells and prewarm SVG fonts on demand.
// Invariants: Preserve measured cell dimensions across protocol probes and run disk eviction once before rendering.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime/protocol_tests.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── external: crossterm [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime/protocol_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/cache_equivalence_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/part_02.rs
// └── crates/jcode-tui/src/tui/ui_viewport/line_effects.rs
use super::*;

use crate::protocol::*;

fn query_font_size() -> (u16, u16) {
    match crossterm::terminal::window_size() {
        Ok(ws) if ws.columns > 0 && ws.rows > 0 && ws.width > 0 && ws.height > 0 => {
            let fw = ws.width / ws.columns;
            let fh = ws.height / ws.rows;
            if fw > 0 && fh > 0 {
                crate::log_info(&format!(
                    "Detected terminal font size: {}x{} pixels/cell (window {}x{} px, {}x{} cells)",
                    fw, fh, ws.width, ws.height, ws.columns, ws.rows
                ));
                (fw, fh)
            } else {
                DEFAULT_PICKER_FONT_SIZE
            }
        }
        _ => DEFAULT_PICKER_FONT_SIZE,
    }
}

fn fast_picker() -> Picker {
    // Use the real cell size from the terminal. Building the picker with the
    // hardcoded halfblocks default (10x20) makes every cell<->pixel conversion
    // wrong on HiDPI displays: images get scaled for 20px rows while Kitty
    // renders them at the true row height, so placeholders/borders end up much
    // taller than the picture.
    let font_size = query_font_size();
    // `from_fontsize` is deprecated upstream in favor of `from_query_stdio` /
    // `halfblocks`, but neither lets us inject an already-measured cell size:
    // `halfblocks` hardcodes 10x20 and there is no public font-size setter. We
    // deliberately keep it to stay correct on HiDPI terminals.
    #[allow(deprecated)]
    let mut picker = Picker::from_fontsize(font_size);
    picker.set_protocol_type(ProtocolType::Halfblocks);
    if let Some(protocol) = infer_protocol_from_env(
        jcode_env::var("TERM").ok().as_deref(),
        jcode_env::var("TERM_PROGRAM").ok().as_deref(),
        jcode_env::var("LC_TERMINAL").ok().as_deref(),
        jcode_env::var("KITTY_WINDOW_ID").ok().as_deref(),
    ) {
        picker.set_protocol_type(protocol);
    }
    picker
}

/// Build a picker via the authoritative stdio capability probe.
///
/// The probe reports the protocol the *outer* terminal actually supports, which
/// is the only way to get crisp graphics inside a multiplexer that masks the
/// outer terminal's identity. ratatui-image has no public font-size setter, and
/// its `from_query_stdio` uses a placeholder 10x20 cell when the terminal does
/// not answer the cell-size query, which breaks HiDPI scaling. So we keep our
/// own font-size-correct `fast_picker()` as the base and only adopt the
/// probe's *protocol* decision. Any probe failure leaves the env-based fast
/// picker untouched.
fn probe_picker() -> Picker {
    let mut picker = fast_picker();
    match Picker::from_query_stdio() {
        Ok(probed) => {
            let mut protocol = probed.protocol_type();
            if protocol == ProtocolType::Iterm2 && real_iterm2_without_opt_in() {
                crate::log_info(
                    "Probe reported iTerm2 images, but iTerm2 image output is disabled;                      falling back to halfblocks",
                );
                protocol = ProtocolType::Halfblocks;
            }
            crate::log_info(&format!(
                "Mermaid picker stdio probe detected protocol: {:?}",
                protocol
            ));
            picker.set_protocol_type(protocol);
        }
        Err(err) => {
            crate::log_warn(&format!(
                "Mermaid picker probe failed ({}); using fast picker fallback",
                err
            ));
        }
    }
    picker
}

/// Start loading the system font database on a background thread.
///
/// Called lazily from [`crate::is_mermaid_lang`] the first time mermaid
/// content is actually detected, NOT at startup: loading the font DB costs
/// tens of milliseconds of CPU and most sessions never render a diagram, so
/// prewarming on every spawn made the font load one of the larger fixed costs
/// of launching a client. Detection happens while markdown is still
/// streaming/rendering, so the DB is warm (or loading concurrently) by the
/// time the first real diagram render needs it; if the render wins the race it
/// just blocks on the same `LazyLock`.
pub(crate) fn prewarm_svg_font_db_async() {
    SVG_FONT_DB_PREWARM_STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("jcode-mermaid-fontdb-prewarm".to_string())
            .spawn(|| {
                let _ = &*SVG_FONT_DB;
            });
    });
}

/// Initialize the global picker.
/// By default jcode probes Orca automatically outside multiplexers and uses
/// environment-based detection elsewhere to avoid waiting on capability responses.
/// Set JCODE_MERMAID_PICKER_PROBE=1 to force the authoritative stdio probe, or
/// =0 to retain the fast path even in Orca. Cache eviction runs once before image
/// rendering can begin so it cannot delete a file between materialization and
/// in-memory cache registration.
pub fn init_picker() {
    PICKER.get_or_init(|| {
        let env_protocol = infer_protocol_from_env(
            jcode_env::var("TERM").ok().as_deref(),
            jcode_env::var("TERM_PROGRAM").ok().as_deref(),
            jcode_env::var("LC_TERMINAL").ok().as_deref(),
            jcode_env::var("KITTY_WINDOW_ID").ok().as_deref(),
        );
        let multiplexer = detect_multiplexer_from_env();
        let probe_override = jcode_env::var("JCODE_MERMAID_PICKER_PROBE")
            .ok()
            .as_deref()
            .and_then(parse_env_bool);
        let mode = decide_picker_init_mode(
            probe_override,
            env_protocol,
            multiplexer,
            jcode_env::var("TERM_PROGRAM").ok().as_deref(),
        );
        crate::log_info(&format!(
            "Mermaid picker init: mode={:?} multiplexer={} env_protocol={:?} probe_override={:?}",
            mode,
            multiplexer.label(),
            env_protocol,
            probe_override
        ));
        let mut picker = match mode {
            PickerInitMode::Fast => fast_picker(),
            PickerInitMode::Probe => probe_picker(),
        };
        apply_multiplexer_protocol_limits(&mut picker, multiplexer);
        Some(picker)
    });
    // Note: the SVG font-DB prewarm is intentionally NOT triggered here.
    // init_picker() runs on every TUI startup, and the font load is only
    // needed if a mermaid diagram is actually rendered; see
    // prewarm_svg_font_db_async() for the lazy trigger.
    // This is intentionally synchronous. An asynchronous pass can observe an
    // image file after it is written but before it is registered in RENDER_CACHE,
    // delete it, and leave stale in-memory metadata that suppresses recovery.
    CACHE_EVICTED.get_or_init(evict_old_cache);
}

/// Force the global picker into Kitty protocol for deterministic benchmarks and
/// tests. No-op if the picker is already initialized. Uses a font-size-correct
/// fast picker base so cell<->pixel math matches a real Kitty terminal.
pub fn force_test_kitty_picker() {
    PICKER.get_or_init(|| {
        let mut picker = fast_picker();
        picker.set_protocol_type(ProtocolType::Kitty);
        Some(picker)
    });
}

/// Get the current protocol type (for debugging/display)
pub fn protocol_type() -> Option<ProtocolType> {
    let real = PICKER
        .get()
        .and_then(|p| p.as_ref().map(|picker| picker.protocol_type()));
    if real.is_some() {
        return real;
    }
    if VIDEO_EXPORT_MODE.load(Ordering::Relaxed) {
        Some(ProtocolType::Halfblocks)
    } else {
        None
    }
}

thread_local! {
    /// Scoped test override for image-protocol availability. The real signal
    /// (PICKER) is a process-global OnceLock that any test can initialize as
    /// a side effect, so "no protocol" tests need a thread-local pin instead
    /// of relying on process-wide ordering.
    static IMAGE_PROTOCOL_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Run `f` with image-protocol availability forced on/off on the current
/// thread (or `None` to restore the real detection).
pub fn with_image_protocol_override<T>(enabled: Option<bool>, f: impl FnOnce() -> T) -> T {
    IMAGE_PROTOCOL_OVERRIDE.with(|cell| {
        let prev = cell.replace(enabled);
        struct Reset<'a>(&'a std::cell::Cell<Option<bool>>, Option<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _reset = Reset(cell, prev);
        f()
    })
}

pub fn image_protocol_available() -> bool {
    if let Some(enabled) = IMAGE_PROTOCOL_OVERRIDE.with(|cell| cell.get()) {
        return enabled;
    }
    PICKER.get().and_then(|p| p.as_ref()).is_some() || VIDEO_EXPORT_MODE.load(Ordering::Relaxed)
}

fn protocol_supports_native_images(
    protocol: Option<ProtocolType>,
    video_export_mode: bool,
) -> bool {
    video_export_mode
        || matches!(
            protocol,
            Some(ProtocolType::Kitty | ProtocolType::Iterm2 | ProtocolType::Sixel)
        )
}

/// Whether Mermaid and other image-only content can use a real terminal image
/// protocol. Unicode half-block rendering intentionally does not count: it is a
/// useful raster fallback, but Mermaid source is more useful than a degraded
/// diagram on terminals without Kitty, iTerm2, or Sixel support.
pub fn native_image_protocol_available() -> bool {
    if let Some(enabled) = IMAGE_PROTOCOL_OVERRIDE.with(|cell| cell.get()) {
        return enabled;
    }
    protocol_supports_native_images(protocol_type(), VIDEO_EXPORT_MODE.load(Ordering::Relaxed))
}

fn protocol_uses_text_image_fallback(
    protocol: Option<ProtocolType>,
    video_export_mode: bool,
) -> bool {
    !video_export_mode && matches!(protocol, Some(ProtocolType::Halfblocks))
}

/// Whether images are currently rendered through ratatui-image's Unicode
/// half-block fallback instead of a native terminal image protocol.
pub fn uses_text_image_fallback() -> bool {
    protocol_uses_text_image_fallback(protocol_type(), VIDEO_EXPORT_MODE.load(Ordering::Relaxed))
}

/// Enable video-export mode: mermaid images produce hash-placeholder lines
/// even without a real terminal image protocol.
pub fn set_video_export_mode(enabled: bool) {
    VIDEO_EXPORT_MODE.store(enabled, Ordering::Relaxed);
}

/// Check if video export mode is active.
pub fn is_video_export_mode() -> bool {
    VIDEO_EXPORT_MODE.load(Ordering::Relaxed)
}

/// Get terminal font size for adaptive sizing
pub fn get_font_size() -> Option<(u16, u16)> {
    PICKER
        .get()
        .and_then(|p| p.as_ref().map(|picker| picker.font_size()))
}

#[cfg(test)]
#[path = "mermaid_runtime/protocol_tests.rs"]
mod protocol_tests;
