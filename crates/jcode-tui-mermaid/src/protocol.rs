// Purpose: Infer terminal graphics protocols and apply multiplexer and user override rules.
// Invariants: Honor explicit probe decisions and use native tmux Sixel only with supporting terminal features.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: image [runtime]
// ├── external: ratatui-image [runtime]
// └── external: tmux [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime/protocol_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// └── crates/jcode-tui-mermaid/src/widget_fit.rs
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerInitMode {
    Fast,
    Probe,
}

/// Terminal multiplexers / agent-multiplexers that sit between jcode and the
/// real outer terminal. Inside any of these the outer terminal's identity env
/// vars (TERM_PROGRAM, KITTY_WINDOW_ID, ...) are masked or rewritten, so
/// env-based protocol detection cannot see whether the outer terminal supports
/// kitty/sixel graphics. The only reliable signal in that case is an
/// authoritative stdio capability probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Multiplexer {
    None,
    Tmux,
    Screen,
    Zellij,
    /// herdr.dev agent multiplexer. Advertises `TERM=xterm-256color` and sets
    /// `HERDR_ENV=1` in every pane, hiding the outer terminal. Recent versions
    /// can pass kitty graphics through to a capable outer terminal.
    Herdr,
}

impl Multiplexer {
    pub(super) fn label(self) -> &'static str {
        match self {
            Multiplexer::None => "none",
            Multiplexer::Tmux => "tmux",
            Multiplexer::Screen => "screen",
            Multiplexer::Zellij => "zellij",
            Multiplexer::Herdr => "herdr",
        }
    }
}

fn env_is_set(value: Option<&str>) -> bool {
    value.map(|v| !v.trim().is_empty()).unwrap_or(false)
}

/// Detect whether jcode is running inside a known multiplexer, using the same
/// signals the multiplexers themselves expose to child processes.
pub(super) fn detect_multiplexer(
    term: Option<&str>,
    tmux: Option<&str>,
    sty: Option<&str>,
    zellij: Option<&str>,
    herdr_env: Option<&str>,
) -> Multiplexer {
    // Herdr wins first: it rewrites TERM to a bland value but always exports
    // HERDR_ENV=1, so it is the most specific signal.
    if env_is_set(herdr_env) {
        return Multiplexer::Herdr;
    }
    if env_is_set(zellij) {
        return Multiplexer::Zellij;
    }
    if env_is_set(tmux) {
        return Multiplexer::Tmux;
    }
    let term = term.unwrap_or("");
    if env_is_set(sty) || term.starts_with("screen") {
        return Multiplexer::Screen;
    }
    if term.starts_with("tmux") {
        return Multiplexer::Tmux;
    }
    Multiplexer::None
}

pub(super) fn detect_multiplexer_from_env() -> Multiplexer {
    detect_multiplexer(
        jcode_env::var_os("TERM")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
        jcode_env::var_os("TMUX")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
        jcode_env::var_os("STY")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
        jcode_env::var_os("ZELLIJ")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
        jcode_env::var_os("HERDR_ENV")
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
    )
}

/// Adjust a detected protocol for multiplexer limitations.
///
/// Zellij supports classic Kitty placements, not Unicode placeholders. Our
/// custom renderer handles that distinction, so Kitty need not be downgraded
/// unless explicitly disabled for an older Zellij build or configuration.
pub(super) fn adjust_protocol_for_multiplexer(
    protocol: ProtocolType,
    multiplexer: Multiplexer,
    zellij_kitty_enabled: bool,
) -> ProtocolType {
    if protocol == ProtocolType::Kitty
        && multiplexer == Multiplexer::Zellij
        && !zellij_kitty_enabled
    {
        ProtocolType::Halfblocks
    } else {
        protocol
    }
}

fn zellij_kitty_images_enabled() -> bool {
    jcode_env::var_os("JCODE_ZELLIJ_KITTY_IMAGES")
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
        .and_then(parse_env_bool)
        .unwrap_or(true)
}

pub(super) fn use_classic_kitty() -> bool {
    #[cfg(test)]
    {
        TEST_CLASSIC_KITTY.with(|value| value.get())
    }
    #[cfg(not(test))]
    {
        detect_multiplexer_from_env() == Multiplexer::Zellij
    }
}

#[cfg(test)]
thread_local! { static TEST_CLASSIC_KITTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(test)]
pub(super) fn with_classic_kitty_for_test<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_CLASSIC_KITTY.with(|value| value.set(self.0));
        }
    }
    let _reset = Reset(TEST_CLASSIC_KITTY.with(|value| value.replace(true)));
    f()
}

pub(super) fn apply_multiplexer_protocol_limits(picker: &mut Picker, multiplexer: Multiplexer) {
    let current = picker.protocol_type();
    let adjusted =
        adjust_protocol_for_multiplexer(current, multiplexer, zellij_kitty_images_enabled());
    if adjusted != current {
        crate::log_info(&format!(
            "Image protocol {:?} disabled inside {}; using {:?}. Unset JCODE_ZELLIJ_KITTY_IMAGES to use classic Kitty placements",
            current,
            multiplexer.label(),
            adjusted
        ));
        picker.set_protocol_type(adjusted);
    }
}

pub(super) fn tmux_reports_native_sixel(sixel_support: &str, client_termfeatures: &str) -> bool {
    sixel_support.trim() == "1"
        && client_termfeatures
            .split(|c: char| c == ',' || c.is_whitespace())
            .any(|feature| feature == "sixel")
}

fn tmux_has_native_sixel() -> bool {
    if detect_multiplexer_from_env() != Multiplexer::Tmux {
        return false;
    }
    let Ok(output) = jcode_env::command("tmux")
        .args([
            "display-message",
            "-p",
            "#{sixel_support}\n#{client_termfeatures}",
        ])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let output = String::from_utf8_lossy(&output.stdout);
    let mut lines = output.lines();
    tmux_reports_native_sixel(lines.next().unwrap_or(""), lines.next().unwrap_or(""))
}

/// Construct image state while allowing a sixel-capable tmux to retain images
/// in its own screen buffer. Other protocols and older tmux versions keep the
/// upstream ratatui-image passthrough behavior.
pub(super) fn new_resize_protocol(picker: &Picker, image: DynamicImage) -> StatefulProtocol {
    if picker.protocol_type() == ProtocolType::Sixel
        && *TMUX_NATIVE_SIXEL.get_or_init(tmux_has_native_sixel)
    {
        let source = ImageSource::new(image, picker.font_size(), image::Rgba([0, 0, 0, 0]));
        StatefulProtocol::new(
            source,
            picker.font_size(),
            StatefulProtocolType::Sixel(Sixel {
                is_tmux: false,
                ..Sixel::default()
            }),
        )
    } else {
        picker.new_resize_protocol(image)
    }
}

pub(super) fn parse_env_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Decide how to initialize the picker.
///
/// * `probe_override` is the parsed value of `JCODE_MERMAID_PICKER_PROBE`
///   (`Some(true)`/`Some(false)` when set explicitly, `None` otherwise) and
///   always wins so users can force either behavior.
/// * Without an override, Orca is probed automatically outside multiplexers:
///   it answers capability queries, including when inline images are disabled,
///   so the probe respects that setting. Other terminals keep the fast path because
///   the upstream stdio probe can block for two seconds if they do not answer.
///   Multiplexer users can opt into the probe with `JCODE_MERMAID_PICKER_PROBE=1`.
pub(super) fn decide_picker_init_mode(
    probe_override: Option<bool>,
    _env_protocol: Option<ProtocolType>,
    multiplexer: Multiplexer,
    term_program: Option<&str>,
) -> PickerInitMode {
    if probe_override.unwrap_or(
        multiplexer == Multiplexer::None
            && term_program.is_some_and(|program| program.eq_ignore_ascii_case("Orca")),
    ) {
        PickerInitMode::Probe
    } else {
        PickerInitMode::Fast
    }
}

/// Parse only the explicit `JCODE_MERMAID_PICKER_PROBE` override into a mode,
/// ignoring env/multiplexer detection. `Some(true)` probes; unset or any other
/// value keeps the historical fast default. Used for the force-on/off path and
/// as a focused unit-test seam.
#[cfg(test)]
pub(super) fn picker_init_mode_from_probe_env(raw: Option<&str>) -> PickerInitMode {
    match raw.and_then(parse_env_bool) {
        Some(true) => PickerInitMode::Probe,
        _ => PickerInitMode::Fast,
    }
}

pub(super) fn infer_protocol_from_env(
    term: Option<&str>,
    term_program: Option<&str>,
    lc_terminal: Option<&str>,
    kitty_window_id: Option<&str>,
) -> Option<ProtocolType> {
    let term = term.unwrap_or("").to_ascii_lowercase();
    let term_program = term_program.unwrap_or("").to_ascii_lowercase();
    let lc_terminal = lc_terminal.unwrap_or("").to_ascii_lowercase();

    // WezTerm advertises several image protocols, but ratatui-image's Kitty
    // path relies on Unicode placeholders that WezTerm does not implement
    // correctly. Its iTerm2 path is the upstream-tested, glitch-free choice.
    // Prefer this explicit terminal identity over TERM/KITTY_WINDOW_ID, which
    // may be inherited or deliberately overridden.
    if term_program.contains("wezterm") || lc_terminal.contains("wezterm") {
        return Some(ProtocolType::Iterm2);
    }

    if kitty_window_id.is_some() {
        return Some(ProtocolType::Kitty);
    }

    if term.contains("kitty")
        || term_program.contains("kitty")
        || term_program.contains("ghostty")
        || term_program.contains("handterm")
    {
        return Some(ProtocolType::Kitty);
    }

    if term_program.contains("iterm") || term.contains("iterm") || lc_terminal.contains("iterm") {
        // Real iTerm2 renders jcode's inline images incorrectly (corrupted
        // scrollback / broken layout), so treat it as having no usable image
        // protocol and fall back to Mermaid source text. Set
        // JCODE_ITERM2_IMAGES=1 to opt back in.
        if iterm2_images_opt_in() {
            return Some(ProtocolType::Iterm2);
        }
        return None;
    }

    // foot has built-in sixel support (since 1.2.0, no libsixel) and sets
    // TERM=foot with no TERM_PROGRAM, so TERM is the signal. foot only
    // advertises DA1 attribute 4 when sixel is enabled at runtime
    // ([tweak].sixel=no) and compile time, so a disabled-sixel foot is still
    // mis-detected here; JCODE_MERMAID_PICKER_PROBE=1 probes the real DA1 and
    // overrides the protocol with the truthful answer.
    if term.starts_with("foot") || term_program.contains("foot") {
        return Some(ProtocolType::Sixel);
    }

    if term.contains("sixel") {
        return Some(ProtocolType::Sixel);
    }

    None
}

/// True when we are running in real iTerm2 (not WezTerm, which also speaks the
/// iTerm2 protocol correctly) and the user has not opted image output back in.
pub(super) fn real_iterm2_without_opt_in() -> bool {
    let term_program = jcode_env::var("TERM_PROGRAM")
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let lc_terminal = jcode_env::var("LC_TERMINAL")
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    if term_program.contains("wezterm") || lc_terminal.contains("wezterm") {
        return false;
    }
    let is_iterm = term_program.contains("iterm")
        || lc_terminal.contains("iterm")
        || jcode_env::var("TERM")
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("iterm");
    is_iterm && !iterm2_images_opt_in()
}

/// Whether the user explicitly opted iTerm2 image output back in.
fn iterm2_images_opt_in() -> bool {
    jcode_env::var_os("JCODE_ITERM2_IMAGES")
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
        .and_then(parse_env_bool)
        .unwrap_or(false)
}
