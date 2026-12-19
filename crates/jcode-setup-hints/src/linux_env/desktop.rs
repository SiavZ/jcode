// Purpose: Encode XKB accelerators, stable desktop slots and KDE shortcut sections.
// Invariants: Preserve user entries when merging and avoid duplicate Jcode slots on reinstall.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux_env/desktop.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// └── crates/jcode-setup-hints/src/linux_env.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/linux_env/desktop.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/linux_env.rs
// └── crates/jcode-setup-hints/src/linux_env/tests.rs
use super::{KeyChord, ScriptBind, xkb_key_name};

/// Map a chord onto GNOME's gsettings accelerator syntax, e.g.
/// `<Super>semicolon` or `<Super><Shift>apostrophe`. jcode's `cmd` maps to
/// `<Super>`. Returns `None` for keys with no XKB name.
pub(crate) fn gnome_binding(chord: &KeyChord) -> Option<String> {
    let key = xkb_key_name(&chord.key)?;
    let mut out = String::new();
    if chord.cmd {
        out.push_str("<Super>");
    }
    if chord.ctrl {
        out.push_str("<Control>");
    }
    if chord.alt {
        out.push_str("<Alt>");
    }
    if chord.shift {
        out.push_str("<Shift>");
    }
    out.push_str(&key);
    Some(out)
}

/// The dconf path for jcode's Nth GNOME custom keybinding. Slot-stable so
/// re-installs overwrite rather than accumulate.
pub(crate) fn gnome_keybinding_path(index: usize) -> String {
    format!(
        "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/jcode-launch-{index}/"
    )
}

/// One GNOME custom keybinding ready to apply via gsettings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GnomeKeybinding {
    /// dconf path (`gnome_keybinding_path` output).
    pub path: String,
    /// Human name shown in GNOME Settings.
    pub name: String,
    /// Command executed on press (the launch script).
    pub command: String,
    /// Accelerator string, e.g. `<Super>semicolon`.
    pub binding: String,
}

/// Resolve script binds into GNOME custom keybindings. Unmappable chords are
/// skipped; returns an empty vec when nothing is expressible.
pub(crate) fn gnome_keybindings(binds: &[ScriptBind]) -> Vec<GnomeKeybinding> {
    binds
        .iter()
        .filter_map(|bind| {
            let binding = gnome_binding(&bind.chord)?;
            Some(GnomeKeybinding {
                path: String::new(), // filled below with a stable slot index
                name: format!("jcode: {}", bind.label),
                command: bind.script.clone(),
                binding,
            })
        })
        .enumerate()
        .map(|(index, mut kb)| {
            kb.path = gnome_keybinding_path(index);
            kb
        })
        .collect()
}

/// Merge jcode's entries into an existing gsettings/dconf string-array value
/// (e.g. `['/a/', '/b/']` or `@as []`), preserving foreign entries and
/// replacing any previous jcode slots (matched on the `jcode-launch-` marker).
/// Used for GNOME keybinding paths and Cinnamon slot names alike. Pure string
/// surgery on the GVariant text format so it is unit-testable without dconf.
pub(crate) fn merge_gnome_keybinding_list(current: &str, ours: &[String]) -> String {
    let mut entries: Vec<String> = Vec::new();
    // Parse the single-quoted entries out of the list text.
    let mut rest = current;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else { break };
        let entry = &after[..end];
        if !entry.contains("jcode-launch-") {
            entries.push(entry.to_string());
        }
        rest = &after[end + 1..];
    }
    entries.extend(ours.iter().cloned());
    let quoted: Vec<String> = entries.iter().map(|e| format!("'{e}'")).collect();
    format!("[{}]", quoted.join(", "))
}

/// Stable dconf slot name for jcode's Nth custom keybinding (Cinnamon/MATE).
pub(crate) fn dconf_slot_name(index: usize) -> String {
    format!("jcode-launch-{index}")
}

/// One dconf-backed custom keybinding (GNOME/Cinnamon/MATE all share the
/// name+command+binding shape, differing only in tree location and value
/// types).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DconfKeybinding {
    /// Slot name, e.g. `jcode-launch-0`.
    pub slot: String,
    pub name: String,
    pub command: String,
    /// Accelerator, e.g. `<Super>semicolon`.
    pub binding: String,
}

/// Resolve script binds into dconf keybindings (accelerator format shared by
/// GNOME, Cinnamon, and MATE). Unmappable chords are skipped.
pub(crate) fn dconf_keybindings(binds: &[ScriptBind]) -> Vec<DconfKeybinding> {
    binds
        .iter()
        .filter_map(|bind| {
            let binding = gnome_binding(&bind.chord)?;
            Some(DconfKeybinding {
                slot: String::new(),
                name: format!("jcode: {}", bind.label),
                command: bind.script.clone(),
                binding,
            })
        })
        .enumerate()
        .map(|(index, mut kb)| {
            kb.slot = dconf_slot_name(index);
            kb
        })
        .collect()
}

/// Map a chord onto KDE's QKeySequence syntax, e.g. `Meta+;` or
/// `Meta+Shift+'`. KDE uses literal punctuation characters, not XKB names.
/// jcode's `cmd` maps to `Meta` (the KDE name for Super).
pub(crate) fn kde_shortcut(chord: &KeyChord) -> Option<String> {
    let key: String = match chord.key.as_str() {
        k if k.len() == 1 => k.to_uppercase(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDown".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "insert" => "Ins".into(),
        "delete" => "Del".into(),
        "enter" => "Return".into(),
        "esc" => "Esc".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        other => {
            if let Some(rest) = other.strip_prefix('f')
                && !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_digit())
            {
                format!("F{rest}")
            } else {
                return None;
            }
        }
    };
    let mut out = String::new();
    if chord.cmd {
        out.push_str("Meta+");
    }
    if chord.ctrl {
        out.push_str("Ctrl+");
    }
    if chord.alt {
        out.push_str("Alt+");
    }
    if chord.shift {
        out.push_str("Shift+");
    }
    out.push_str(&key);
    Some(out)
}

/// Stable desktop-file name for jcode's Nth KDE launch shortcut.
pub(crate) fn kde_desktop_file_name(index: usize) -> String {
    format!("jcode-launch-{index}.desktop")
}

/// One KDE launch shortcut: a hidden desktop file plus its
/// `kglobalshortcutsrc` `[services][...]` binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KdeShortcut {
    pub desktop_file_name: String,
    pub desktop_file_body: String,
    /// The `_launch=` accelerator for `[services][<desktop_file_name>]`.
    pub launch_shortcut: String,
}

/// Resolve script binds into KDE launch shortcuts. Unmappable chords are
/// skipped.
pub(crate) fn kde_shortcuts(binds: &[ScriptBind]) -> Vec<KdeShortcut> {
    binds
        .iter()
        .filter_map(|bind| {
            let shortcut = kde_shortcut(&bind.chord)?;
            Some((bind, shortcut))
        })
        .enumerate()
        .map(|(index, (bind, shortcut))| KdeShortcut {
            desktop_file_name: kde_desktop_file_name(index),
            desktop_file_body: format!(
                "[Desktop Entry]\nType=Application\nName=jcode: {label}\nExec={script}\nNoDisplay=true\nStartupNotify=false\nX-KDE-GlobalAccel-CommandShortcut=true\n",
                label = bind.label,
                script = bind.script,
            ),
            launch_shortcut: shortcut,
        })
        .collect()
}

/// Upsert `_launch=` entries for jcode's services into `kglobalshortcutsrc`
/// INI text: existing `[services][jcode-launch-*.desktop]` sections are
/// replaced, other sections are preserved, and missing sections are appended.
/// Pure so the INI surgery is unit-testable.
pub(crate) fn upsert_kde_shortcut_sections(current: &str, shortcuts: &[KdeShortcut]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut skipping = false;
    for line in current.lines() {
        if line.starts_with('[') {
            skipping = line.starts_with("[services][jcode-launch-");
        }
        if !skipping {
            out.push(line.to_string());
        }
    }
    // Drop trailing blank lines so appended sections stay tidy.
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    for sc in shortcuts {
        out.push(String::new());
        out.push(format!("[services][{}]", sc.desktop_file_name));
        out.push(format!("_launch={}", sc.launch_shortcut));
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}
