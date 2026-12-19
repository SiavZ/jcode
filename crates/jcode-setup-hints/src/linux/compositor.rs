// Purpose: Route desktop installs and update managed sections of Niri and flat compositor configurations.
// Invariants: Back up existing files before replacement, skip unchanged writes and reject unsupported automatic removal.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/linux_env.rs
// ├── crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: compositor-IPC [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// └── crates/jcode-setup-hints/src/startup.rs
use super::desktop::{
    install_cinnamon_launch_hotkeys, install_gnome_launch_hotkeys, install_kde_launch_hotkeys,
    install_mate_launch_hotkeys, install_xfce_launch_hotkeys,
};
use super::*;
use anyhow::Context;
/// Install (or refresh) the launch hotkeys for the detected compositor.
/// Returns `Ok(true)` if anything was changed.
#[cfg(target_os = "linux")]
pub(crate) fn install_linux_launch_hotkeys(comp: linux_env::LinuxCompositor) -> Result<bool> {
    use linux_env::LinuxCompositor;
    match comp {
        LinuxCompositor::Niri => install_niri_launch_hotkeys(),
        LinuxCompositor::Gnome => install_gnome_launch_hotkeys(),
        LinuxCompositor::Kde => install_kde_launch_hotkeys(),
        LinuxCompositor::Cinnamon => install_cinnamon_launch_hotkeys(),
        LinuxCompositor::Mate => install_mate_launch_hotkeys(),
        LinuxCompositor::Xfce => install_xfce_launch_hotkeys(),
        other => install_flat_launch_hotkeys(other),
    }
}

/// Refuse to run the installer for an uninstall request. Linux hotkeys are
/// written through several compositor-specific stores, and no safe common
/// removal operation exists yet.
#[cfg(target_os = "linux")]
pub(crate) fn uninstall_linux_launch_hotkeys() -> Result<()> {
    anyhow::bail!(
        "automatic launch-hotkey removal is not supported for this Linux desktop; no changes were made"
    )
}

/// Install (or refresh) the niri launch-hotkey binds into the user's
/// `config.kdl`. Writes a timestamped backup before modifying, and is a no-op
/// when the managed block already matches. Returns `Ok(true)` if the config was
/// changed.
#[cfg(target_os = "linux")]
fn install_niri_launch_hotkeys() -> Result<bool> {
    let Some(config_path) = niri_config_path() else {
        anyhow::bail!("could not locate niri config path");
    };
    if !config_path.exists() {
        anyhow::bail!("niri config not found at {}", config_path.display());
    }

    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "jcode".to_string());
    let terminal = linux_launch_terminal();
    let hotkeys = resolve_linux_hotkeys();

    let Some(block) = linux_niri::render_niri_block(&hotkeys, &exe_path, &terminal, "    ") else {
        anyhow::bail!("no installable launch hotkeys for niri");
    };

    let current = std::fs::read_to_string(&config_path)
        .with_context(|| format!("reading {}", config_path.display()))?;
    let result = linux_niri::splice_managed_block(&current, &block);
    if !result.changed {
        return Ok(false);
    }

    backup_compositor_config(&config_path);

    storage::write_bytes(&config_path, result.text.as_bytes())
        .with_context(|| format!("writing {}", config_path.display()))?;
    jcode_logging::info(&format!(
        "installed {} niri launch hotkey(s) into {}",
        hotkeys.len(),
        config_path.display()
    ));
    Ok(true)
}

/// Install (or refresh) the launch-hotkey binds for a flat `#`-commented
/// compositor config (Hyprland/omarchy, sway, i3). Bind lines execute launch
/// scripts written under `~/.jcode/hotkey/`, so the config never embeds shell
/// one-liners. Writes a timestamped backup before modifying; no-op when the
/// managed block already matches. Returns `Ok(true)` if the config changed.
#[cfg(target_os = "linux")]
fn install_flat_launch_hotkeys(comp: linux_env::LinuxCompositor) -> Result<bool> {
    let Some(config_path) = flat_compositor_config_path(comp) else {
        anyhow::bail!("could not locate {} config path", comp.name());
    };
    if !config_path.exists() {
        anyhow::bail!(
            "{} config not found at {}",
            comp.name(),
            config_path.display()
        );
    }

    let binds = write_linux_launch_scripts()?;
    let block = match comp {
        linux_env::LinuxCompositor::Hyprland => linux_env::render_hyprland_block(&binds),
        linux_env::LinuxCompositor::Sway | linux_env::LinuxCompositor::I3 => {
            linux_env::render_sway_block(&binds)
        }
        linux_env::LinuxCompositor::Bspwm => linux_env::render_sxhkd_block(&binds),
        linux_env::LinuxCompositor::Niri
        | linux_env::LinuxCompositor::Gnome
        | linux_env::LinuxCompositor::Kde
        | linux_env::LinuxCompositor::Cinnamon
        | linux_env::LinuxCompositor::Mate
        | linux_env::LinuxCompositor::Xfce => {
            unreachable!("handled by dedicated install paths")
        }
    };
    let Some(block) = block else {
        anyhow::bail!("no installable launch hotkeys for {}", comp.name());
    };

    let current = std::fs::read_to_string(&config_path)
        .with_context(|| format!("reading {}", config_path.display()))?;
    let result = linux_env::splice_flat_managed_block(&current, &block);
    if !result.changed {
        return Ok(false);
    }

    backup_compositor_config(&config_path);

    storage::write_bytes(&config_path, result.text.as_bytes())
        .with_context(|| format!("writing {}", config_path.display()))?;
    jcode_logging::info(&format!(
        "installed {} {} launch hotkey(s) into {}",
        binds.len(),
        comp.name(),
        config_path.display()
    ));

    reload_compositor_config(comp);
    Ok(true)
}

/// Ask the compositor to reload its config so new binds take effect without a
/// re-login. niri and Hyprland watch their config files, so only sway/i3 and
/// sxhkd need an explicit poke. Best-effort.
#[cfg(target_os = "linux")]
fn reload_compositor_config(comp: linux_env::LinuxCompositor) {
    let cmd: &[&str] = match comp {
        linux_env::LinuxCompositor::Sway => &["swaymsg", "reload"],
        linux_env::LinuxCompositor::I3 => &["i3-msg", "reload"],
        // sxhkd re-reads its config on SIGUSR1.
        linux_env::LinuxCompositor::Bspwm => &["pkill", "-USR1", "-x", "sxhkd"],
        _ => return,
    };
    match jcode_env::command(cmd[0])
        .args(&cmd[1..])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => jcode_logging::warn(&format!(
            "{} exited with {status} while reloading hotkey binds",
            cmd[0]
        )),
        Err(err) => jcode_logging::warn(&format!("failed to run {} reload: {err}", cmd[0])),
    }
}
