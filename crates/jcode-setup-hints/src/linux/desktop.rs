// Purpose: Install GNOME, Cinnamon, MATE, XFCE and KDE launch bindings through their native stores.
// Invariants: Keep unrelated shortcut entries and propagate failures writing required settings.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux_env/desktop.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: Linux-settings [runtime]
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// └── crates/jcode-setup-hints/src/linux/compositor.rs
use super::*;
use anyhow::Context;
/// Write one dconf key. Errors bubble up so a missing dconf binary fails the
/// install with a clear message. dconf is used instead of gsettings because it
/// does not require the settings-daemon schemas to be installed in the running
/// environment, and the desktops' media-keys plugins read dconf directly.
#[cfg(target_os = "linux")]
fn dconf_write(path: &str, value: &str) -> Result<()> {
    let status = jcode_env::command("dconf")
        .args(["write", path, value])
        .status()
        .context("failed to run dconf (is this a GNOME-family session?)")?;
    if !status.success() {
        anyhow::bail!("dconf write {path} failed with {status}");
    }
    Ok(())
}

/// Write one dconf key only when its value differs; reports whether a write
/// happened so installers can distinguish "installed" from "already up to
/// date".
#[cfg(target_os = "linux")]
fn dconf_write_checked(path: &str, value: &str) -> Result<bool> {
    if dconf_read(path) == value {
        return Ok(false);
    }
    dconf_write(path, value)?;
    Ok(true)
}

/// Quote a string as a GVariant string literal for `dconf write`.
#[cfg(target_os = "linux")]
fn gvariant_string(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Install (or refresh) the launch hotkeys as GNOME custom keybindings via
/// dconf. Slot-stable paths make re-installs overwrite in place, and the
/// custom-keybindings list merge preserves the user's own entries. GNOME
/// applies dconf changes immediately; no reload needed.
#[cfg(target_os = "linux")]
pub(super) fn install_gnome_launch_hotkeys() -> Result<bool> {
    let binds = write_linux_launch_scripts()?;
    let keybindings = linux_env::gnome_keybindings(&binds);
    if keybindings.is_empty() {
        anyhow::bail!("no installable launch hotkeys for GNOME");
    }

    // Point the custom-keybindings list at our slots (plus everything the
    // user already had).
    let list_path = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";
    let current = gnome_keybinding_list();
    let ours: Vec<String> = keybindings.iter().map(|kb| kb.path.clone()).collect();
    let merged = linux_env::merge_gnome_keybinding_list(&current, &ours);
    let mut changed = dconf_write_checked(list_path, &merged)?;

    for kb in &keybindings {
        changed |= dconf_write_checked(&format!("{}name", kb.path), &gvariant_string(&kb.name))?;
        changed |= dconf_write_checked(
            &format!("{}command", kb.path),
            &gvariant_string(&kb.command),
        )?;
        changed |= dconf_write_checked(
            &format!("{}binding", kb.path),
            &gvariant_string(&kb.binding),
        )?;
    }

    jcode_logging::info(&format!(
        "installed {} GNOME launch hotkey(s) via dconf",
        keybindings.len()
    ));
    Ok(changed)
}

/// Install (or refresh) the launch hotkeys as Cinnamon custom keybindings.
/// Same dconf-backed shape as GNOME but under `/org/cinnamon/`, with slot
/// names (not paths) in `custom-list` and array-typed bindings.
#[cfg(target_os = "linux")]
pub(super) fn install_cinnamon_launch_hotkeys() -> Result<bool> {
    let binds = write_linux_launch_scripts()?;
    let keybindings = linux_env::dconf_keybindings(&binds);
    if keybindings.is_empty() {
        anyhow::bail!("no installable launch hotkeys for Cinnamon");
    }

    let list_path = "/org/cinnamon/desktop/keybindings/custom-list";
    let current = dconf_read(list_path);
    let ours: Vec<String> = keybindings.iter().map(|kb| kb.slot.clone()).collect();
    let merged = linux_env::merge_gnome_keybinding_list(&current, &ours);
    let mut changed = dconf_write_checked(list_path, &merged)?;

    for kb in &keybindings {
        let base = format!(
            "/org/cinnamon/desktop/keybindings/custom-keybindings/{}/",
            kb.slot
        );
        changed |= dconf_write_checked(&format!("{base}name"), &gvariant_string(&kb.name))?;
        changed |= dconf_write_checked(&format!("{base}command"), &gvariant_string(&kb.command))?;
        // Cinnamon bindings are arrays of accelerator strings.
        changed |= dconf_write_checked(
            &format!("{base}binding"),
            &format!("[{}]", gvariant_string(&kb.binding)),
        )?;
    }

    jcode_logging::info(&format!(
        "installed {} Cinnamon launch hotkey(s) via dconf",
        keybindings.len()
    ));
    Ok(changed)
}

/// Install (or refresh) the launch hotkeys as MATE custom keybindings under
/// `/org/mate/desktop/keybindings/`. MATE discovers slots from the dconf tree
/// itself, so there is no master list to merge.
#[cfg(target_os = "linux")]
pub(super) fn install_mate_launch_hotkeys() -> Result<bool> {
    let binds = write_linux_launch_scripts()?;
    let keybindings = linux_env::dconf_keybindings(&binds);
    if keybindings.is_empty() {
        anyhow::bail!("no installable launch hotkeys for MATE");
    }

    let mut changed = false;
    for kb in &keybindings {
        let base = format!("/org/mate/desktop/keybindings/{}/", kb.slot);
        changed |= dconf_write_checked(&format!("{base}name"), &gvariant_string(&kb.name))?;
        // MATE calls the command key `action`.
        changed |= dconf_write_checked(&format!("{base}action"), &gvariant_string(&kb.command))?;
        changed |= dconf_write_checked(&format!("{base}binding"), &gvariant_string(&kb.binding))?;
    }

    jcode_logging::info(&format!(
        "installed {} MATE launch hotkey(s) via dconf",
        keybindings.len()
    ));
    Ok(changed)
}

/// Install (or refresh) the launch hotkeys as XFCE keyboard shortcuts via
/// xfconf-query. Stale jcode entries bound to accelerators we no longer use
/// are removed so a re-baked chord layout never leaves orphaned bindings.
#[cfg(target_os = "linux")]
pub(super) fn install_xfce_launch_hotkeys() -> Result<bool> {
    let binds = write_linux_launch_scripts()?;

    let mut wanted: Vec<(String, String)> = Vec::new();
    for bind in &binds {
        if let Some(accel) = linux_env::gnome_binding(&bind.chord) {
            wanted.push((format!("/commands/custom/{accel}"), bind.script.clone()));
        }
    }
    if wanted.is_empty() {
        anyhow::bail!("no installable launch hotkeys for XFCE");
    }

    let existing = xfce_shortcut_commands_text();
    let mut changed = false;

    // Remove stale jcode entries bound to accelerators we no longer use.
    for line in existing.lines() {
        let Some((prop, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if value.trim().contains("/launch_jcode_") && !wanted.iter().any(|(p, _)| p == prop) {
            let _removal = jcode_env::command("xfconf-query")
                .args(["-c", "xfce4-keyboard-shortcuts", "-p", prop, "-r"])
                .status();
            changed = true;
        }
    }

    for (prop, script) in &wanted {
        let already = existing.lines().any(|line| {
            line.split_once(char::is_whitespace)
                .is_some_and(|(p, v)| p == *prop && v.trim() == script)
        });
        if already {
            continue;
        }
        let status = jcode_env::command("xfconf-query")
            .args([
                "-c",
                "xfce4-keyboard-shortcuts",
                "-p",
                prop,
                "-n",
                "-t",
                "string",
                "-s",
                script,
            ])
            .status()
            .context("failed to run xfconf-query (is this an XFCE session?)")?;
        if !status.success() {
            anyhow::bail!("xfconf-query set {prop} failed with {status}");
        }
        changed = true;
    }

    jcode_logging::info(&format!(
        "installed {} XFCE launch hotkey(s) via xfconf",
        wanted.len()
    ));
    Ok(changed)
}

/// Install (or refresh) the launch hotkeys as KDE global shortcuts: one hidden
/// desktop file per hotkey plus a `_launch=` binding in `kglobalshortcutsrc`.
/// kglobalaccel watches for desktop-file changes; a re-login may be needed on
/// older Plasma versions.
#[cfg(target_os = "linux")]
pub(super) fn install_kde_launch_hotkeys() -> Result<bool> {
    let binds = write_linux_launch_scripts()?;
    let shortcuts = linux_env::kde_shortcuts(&binds);
    if shortcuts.is_empty() {
        anyhow::bail!("no installable launch hotkeys for KDE");
    }

    let apps_dir = kde_applications_dir()
        .ok_or_else(|| anyhow::anyhow!("could not locate ~/.local/share/applications"))?;
    std::fs::create_dir_all(&apps_dir)?;
    for sc in &shortcuts {
        std::fs::write(apps_dir.join(&sc.desktop_file_name), &sc.desktop_file_body)?;
    }

    let rc_path = kde_globalshortcutsrc_path()
        .ok_or_else(|| anyhow::anyhow!("could not locate kglobalshortcutsrc"))?;
    let current = std::fs::read_to_string(&rc_path).unwrap_or_else(|_| String::new());
    let updated = linux_env::upsert_kde_shortcut_sections(&current, &shortcuts);
    let changed = updated != current;
    if changed {
        if rc_path.exists() {
            backup_compositor_config(&rc_path);
        }
        storage::write_bytes(&rc_path, updated.as_bytes())
            .with_context(|| format!("writing {}", rc_path.display()))?;
    }

    // Nudge kglobalaccel to re-read its config. Best-effort: the shortcuts
    // still land after the next login if the daemon isn't reachable.
    let _reload = jcode_env::command("kquitapp6")
        .arg("kglobalaccel")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    jcode_logging::info(&format!(
        "installed {} KDE launch hotkey(s) ({} + desktop files)",
        shortcuts.len(),
        rc_path.display()
    ));
    Ok(changed)
}
