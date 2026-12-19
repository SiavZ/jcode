// Purpose: Encode launch and desktop forwarding commands and splice the managed region into Niri KDL.
// Invariants: Escape shell and KDL independently and preserve text outside the managed region.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/linux_niri/tests.rs
// └── crates/jcode-setup-hints/src/linux_niri_shortcut_tests.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/linux_niri/tests.rs
// └── crates/jcode-setup-hints/src/linux_niri_shortcut_tests.rs
//! Render and install global "launch a new jcode" hotkeys on Linux/niri.
//!
//! Unlike macOS, a Wayland client cannot grab system-wide hotkeys: the
//! `global-hotkey` crate only works on X11/macOS. The portable, correct
//! mechanism on Wayland is to ask the **compositor** to bind the key, so on niri
//! we generate `bind` lines and splice them into the user's
//! `~/.config/niri/config.kdl` `binds { }` block. niri watches its config and
//! hot-reloads on save, so the bindings take effect without a restart.
//!
//! Two layers, mirroring the macOS module:
//!
//! * The **pure** renderer ([`render_niri_block`], [`chord_to_niri_bind`]) turns
//!   resolved launch hotkeys into the exact KDL text we manage. This is what the
//!   unit tests assert, so the bindings the user sees are exactly what we can
//!   check without touching their machine.
//! * The **install** glue ([`splice_managed_block`]) replaces our marked region
//!   inside the existing `binds { }` block (or inserts one), leaving every other
//!   line untouched.
//!
//! Regular `cmd+;` and `cmd+'` bindings forward Desktop's pinned/home session
//! aliases when `jcode-desktop` is focused. This runtime route uses `niri`, `jq`,
//! and `wtype`. Other apps (or unavailable focus information) retain the terminal
//! launcher, as do all self-dev and modified bindings. A forwarding failure does
//! not also launch a terminal.
//!
//! The managed region is delimited by sentinel comments so re-installs are
//! idempotent and a user can hand-remove it cleanly:
//!
//! ```text
//!     // >>> jcode launch hotkeys (managed) >>>
//!     Alt+Semicolon hotkey-overlay-title="jcode: home" { spawn "sh" "-c" "..."; }
//!     // <<< jcode launch hotkeys (managed) <<<
//! ```

use crate::keymap::KeyChord;

/// Opening sentinel for the managed bind region inside `binds { }`.
pub(crate) const NIRI_BLOCK_BEGIN: &str = "// >>> jcode launch hotkeys (managed) >>>";
/// Closing sentinel for the managed bind region inside `binds { }`.
pub(crate) const NIRI_BLOCK_END: &str = "// <<< jcode launch hotkeys (managed) <<<";

/// One resolved hotkey ready to render as a niri bind: the chord, the target
/// directory, a human label, and whether it is a self-dev session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NiriHotkey {
    pub chord: KeyChord,
    /// Concrete directory to launch jcode in (already resolved from any
    /// `$HOME`/`$LAST_DIR` sentinel).
    pub dir: String,
    /// Short human label, e.g. the repo's directory name.
    pub label: String,
    /// Pass the `self-dev` subcommand.
    pub self_dev: bool,
}

/// Map a jcode modifier+key chord onto niri's KDL key syntax.
///
/// niri uses `+`-joined modifiers followed by an XKB key name, e.g.
/// `Alt+Semicolon`, `Super+Shift+Apostrophe`. We translate jcode's `cmd`
/// modifier to `Super` (the Wayland super/meta key) since there is no Command
/// key on Linux. Returns `None` for keys niri cannot name.
pub(crate) fn chord_to_niri_bind(chord: &KeyChord) -> Option<String> {
    let key = niri_key_name(&chord.key)?;
    let mut parts: Vec<&str> = Vec::new();
    // jcode `cmd` == macOS Command == Wayland Super.
    if chord.cmd {
        parts.push("Super");
    }
    if chord.ctrl {
        parts.push("Ctrl");
    }
    if chord.alt {
        parts.push("Alt");
    }
    if chord.shift {
        parts.push("Shift");
    }
    let mods = parts.join("+");
    if mods.is_empty() {
        Some(key)
    } else {
        Some(format!("{mods}+{key}"))
    }
}

/// Translate a canonical jcode key token into the XKB key name niri expects.
/// Returns `None` for tokens with no stable niri spelling.
fn niri_key_name(key: &str) -> Option<String> {
    let named = match key {
        ";" => "Semicolon",
        "'" => "Apostrophe",
        "[" => "bracketleft",
        "]" => "bracketright",
        "\\" => "backslash",
        "/" => "slash",
        "," => "comma",
        "." => "period",
        "-" => "minus",
        "=" => "equal",
        "`" => "grave",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "delete" => "Delete",
        "backspace" => "BackSpace",
        "enter" => "Return",
        "esc" => "Escape",
        "tab" => "Tab",
        "space" => "space",
        other => {
            // Single letters: niri accepts the lowercase XKB name (`a`..`z`).
            if other.len() == 1 && other.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Some(other.to_string());
            }
            // Function keys f1..f24 -> F1..F24.
            if let Some(rest) = other.strip_prefix('f')
                && !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_digit())
            {
                return Some(format!("F{rest}"));
            }
            return None;
        }
    };
    Some(named.to_string())
}

/// Escape a string for inclusion inside a KDL double-quoted string.
fn kdl_escape(input: &str) -> String {
    input.replace('\\', "\\\\").replace('"', "\\\"")
}

/// POSIX-shell single-quote escaping for an argument passed via `sh -c`.
fn sh_single_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', r#"'\''"#))
}

/// Build the `sh -c` command string a bind runs to open jcode in `dir`.
///
/// We `cd` into the directory (falling back to `$HOME` if it has since been
/// removed), then launch jcode via the user's terminal. The terminal is chosen
/// by `terminal` (e.g. `kitty`); we pass it the jcode executable directly.
fn launch_shell_command(
    exe_path: &str,
    terminal: &str,
    dir: &str,
    chord: &str,
    self_dev: bool,
) -> String {
    let dir_q = sh_single_quote(dir);
    let exe_q = sh_single_quote(exe_path);
    let term_q = sh_single_quote(terminal);
    let chord_q = sh_single_quote(chord);
    let subcmd = if self_dev { " self-dev" } else { "" };
    // These global bindings consume Desktop's own shortcuts. Forward non-Super
    // aliases instead of synthesizing the intercepted chord and looping. Keep
    // the existing launcher verbatim for every other app/chord and self-dev.
    let desktop_keys = match (self_dev, chord) {
        (false, "cmd+;") => Some("-M ctrl -M alt -k Return -m alt -m ctrl"),
        (false, "cmd+'") => Some("-M ctrl -k t -m ctrl"),
        _ => None,
    };
    let desktop_route = desktop_keys
        .map(|keys| {
            format!(
                "if [ \"$(niri msg -j focused-window 2>/dev/null | jq -r '.app_id // empty' 2>/dev/null)\" = 'jcode-desktop' ]; then exec wtype {keys}; fi; "
            )
        })
        .unwrap_or_default();
    // cd with $HOME fallback, then exec the terminal running jcode.
    format!(
        "{desktop_route}if [ -d {dir_q} ]; then cd {dir_q}; else cd \"$HOME\"; fi; exec {term_q} {exe_q} --spawn-hotkey {chord_q}{subcmd}",
        dir_q = dir_q,
        term_q = term_q,
        exe_q = exe_q,
        chord_q = chord_q,
        subcmd = subcmd,
    )
}

/// Render a single niri `bind` line for one hotkey, or `None` if the chord
/// cannot be expressed in niri.
pub(crate) fn render_niri_bind_line(
    hotkey: &NiriHotkey,
    exe_path: &str,
    terminal: &str,
    indent: &str,
) -> Option<String> {
    let bind = chord_to_niri_bind(&hotkey.chord)?;
    let title = if hotkey.self_dev {
        format!("jcode: {} (self-dev)", hotkey.label)
    } else {
        format!("jcode: {}", hotkey.label)
    };
    let shell = launch_shell_command(
        exe_path,
        terminal,
        &hotkey.dir,
        &hotkey.chord.canonical(),
        hotkey.self_dev,
    );
    Some(format!(
        "{indent}{bind} hotkey-overlay-title=\"{title}\" {{ spawn \"sh\" \"-c\" \"{shell}\"; }}",
        indent = indent,
        bind = bind,
        title = kdl_escape(&title),
        shell = kdl_escape(&shell),
    ))
}

/// Render the full managed block (sentinels + one bind per hotkey), indented to
/// sit inside `binds { }`. Hotkeys niri cannot express are skipped. Returns
/// `None` when no hotkey could be rendered.
pub(crate) fn render_niri_block(
    hotkeys: &[NiriHotkey],
    exe_path: &str,
    terminal: &str,
    indent: &str,
) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for hk in hotkeys {
        if let Some(line) = render_niri_bind_line(hk, exe_path, terminal, indent) {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut out = String::new();
    out.push_str(indent);
    out.push_str(NIRI_BLOCK_BEGIN);
    out.push('\n');
    for line in &lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(indent);
    out.push_str(NIRI_BLOCK_END);
    Some(out)
}

/// Result of splicing the managed block into a config: the new text plus whether
/// anything actually changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpliceResult {
    pub text: String,
    pub changed: bool,
}

/// Splice `block` (a fully-rendered managed region, no trailing newline) into
/// `config`'s `binds { }` section.
///
/// Behavior:
/// - If a previous managed region (between the sentinels) exists, replace it in
///   place. This keeps re-installs idempotent and position-stable.
/// - Otherwise, insert the block just inside the opening `binds {` line.
/// - If there is no `binds {` block at all, append a fresh `binds { ... }` at
///   the end of the file.
///
/// Returns `changed = false` (and the original text) when the existing managed
/// region already equals `block`, so callers can skip a no-op write.
pub(crate) fn splice_managed_block(config: &str, block: &str) -> SpliceResult {
    // 1) Replace an existing managed region if present.
    if let (Some(begin_idx), Some(end_line_end)) = find_managed_region(config) {
        // A managed region written by an older version may sit inside a nested
        // `binds` node (see #719). Relocating it is the only way to recover:
        // strip it here and fall through to the normal top-level insert.
        if brace_depth_before(config, begin_idx) > 1 {
            let mut without = String::with_capacity(config.len());
            without.push_str(&config[..begin_idx]);
            without.push_str(&config[end_line_end..]);
            let relocated = splice_managed_block(&without, block);
            return SpliceResult {
                text: relocated.text,
                changed: true,
            };
        }
        // begin_idx is the byte offset of the start of the BEGIN line; the
        // managed region runs through the end of the END line (including its
        // trailing newline). Re-emit `block` plus that newline so the result is
        // byte-identical to a fresh insert (keeps re-installs idempotent).
        let before = &config[..begin_idx];
        let after = &config[end_line_end..];
        let new_text = format!("{before}{block}\n{after}");
        let changed = new_text != config;
        return SpliceResult {
            text: new_text,
            changed,
        };
    }

    // 2) Insert just inside an existing `binds {` block.
    if let Some(insert_at) = binds_block_insert_point(config) {
        let before = &config[..insert_at];
        let after = &config[insert_at..];
        // Terminate the block with a newline so the END sentinel never runs into
        // the following bind line (which would later swallow it on replace).
        let new_text = format!("{before}{block}\n{after}");
        return SpliceResult {
            text: new_text,
            changed: true,
        };
    }

    // 3) No binds block: append a new one.
    let mut new_text = config.to_string();
    if !new_text.is_empty() && !new_text.ends_with('\n') {
        new_text.push('\n');
    }
    new_text.push_str("\nbinds {\n");
    new_text.push_str(block);
    new_text.push('\n');
    new_text.push_str("}\n");
    SpliceResult {
        text: new_text,
        changed: true,
    }
}

/// Find the byte range of an existing managed region: `(start_of_BEGIN_line,
/// end_of_END_line_including_newline)`. Returns `None` if either sentinel is
/// missing.
fn find_managed_region(config: &str) -> (Option<usize>, Option<usize>) {
    let Some(begin_pos) = config.find(NIRI_BLOCK_BEGIN) else {
        return (None, None);
    };
    // Back up to the start of the BEGIN line (include its indentation).
    let line_start = config[..begin_pos].rfind('\n').map(|i| i + 1).unwrap_or(0);

    let Some(end_pos) = config[begin_pos..].find(NIRI_BLOCK_END) else {
        return (Some(line_start), None);
    };
    let end_abs = begin_pos + end_pos;
    // Extend through the rest of the END line, including its trailing newline.
    let line_end = match config[end_abs..].find('\n') {
        Some(nl) => end_abs + nl + 1,
        None => config.len(),
    };
    (Some(line_start), Some(line_end))
}

/// Byte offset just after the first `binds {` opening line's newline, i.e. the
/// point to insert new binds so they land inside the block. Returns `None` if no
/// `binds {` block exists.
fn binds_block_insert_point(config: &str) -> Option<usize> {
    for (idx, line) in line_offsets(config) {
        // Only a *top-level* `binds { }` node holds global launch bindings.
        // A nested one (e.g. `recent-windows { binds { ... } }`) accepts a
        // different, much smaller action set, and niri rejects the whole
        // config when a `spawn` action lands there (see #719).
        if brace_depth_before(config, idx) != 0 {
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("binds") && trimmed.trim_end().ends_with('{') {
            // Insert right after this line's terminating newline.
            let after_line = idx + line.len();
            // line includes no newline; advance past it if present.
            return Some(if config[after_line..].starts_with('\n') {
                after_line + 1
            } else {
                after_line
            });
        }
    }
    None
}

/// KDL brace nesting depth at byte offset `upto`, ignoring braces inside
/// double-quoted strings, `//` line comments, and `/* */` block comments.
///
/// Block comments matter and are easy to miss: they may contain *unbalanced*
/// braces, which real niri accepts. Counting those would make every following
/// node look nested and hide the genuine top-level `binds` node.
fn brace_depth_before(config: &str, upto: usize) -> i32 {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut in_comment = false;
    let mut in_block_comment = false;
    let bytes = config.as_bytes();
    let mut i = 0;
    while i < upto.min(bytes.len()) {
        let c = bytes[i] as char;
        if in_block_comment {
            if c == '*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                in_block_comment = false;
                i += 1;
            }
        } else if in_comment {
            if c == '\n' {
                in_comment = false;
            }
        } else if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            in_comment = true;
            i += 1;
        } else if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            in_block_comment = true;
            i += 1;
        } else if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
        }
        i += 1;
    }
    depth
}

/// Iterate `(byte_offset, line_without_newline)` pairs.
fn line_offsets(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        if ch == '\n' {
            out.push((start, &s[start..i]));
            start = i + 1;
        }
    }
    if start < s.len() {
        out.push((start, &s[start..]));
    }
    out
}

#[cfg(all(test, unix))]
#[path = "linux_niri_shortcut_tests.rs"]
mod shortcut_tests;

#[cfg(test)]
mod tests;
