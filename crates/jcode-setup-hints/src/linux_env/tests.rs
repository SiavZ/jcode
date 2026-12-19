// Purpose: Verify compositor detection, generated commands and desktop binding merges with synthetic inputs.
// Invariants: Check quoting and idempotence without writing live desktop preferences.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux_env/tests.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/linux_env.rs
// └── crates/jcode-setup-hints/src/linux_env/desktop.rs
use super::desktop::{dconf_slot_name, gnome_keybinding_path};
use super::*;

fn chord(s: &str) -> KeyChord {
    KeyChord::parse(s).unwrap()
}

fn bind(chord_str: &str, script: &str, label: &str, self_dev: bool) -> ScriptBind {
    ScriptBind {
        chord: chord(chord_str),
        script: script.to_string(),
        label: label.to_string(),
        self_dev,
    }
}

fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    }
}

#[test]
fn detects_compositors_from_sockets_and_desktop_names() {
    type Case<'a> = (Vec<(&'a str, &'a str)>, Option<LinuxCompositor>);
    let cases: Vec<Case> = vec![
        (
            vec![("NIRI_SOCKET", "/run/niri.sock")],
            Some(LinuxCompositor::Niri),
        ),
        (
            vec![("HYPRLAND_INSTANCE_SIGNATURE", "abc123")],
            Some(LinuxCompositor::Hyprland),
        ),
        // omarchy sets XDG_CURRENT_DESKTOP=Hyprland.
        (
            vec![("XDG_CURRENT_DESKTOP", "Hyprland")],
            Some(LinuxCompositor::Hyprland),
        ),
        (
            vec![("SWAYSOCK", "/run/sway.sock")],
            Some(LinuxCompositor::Sway),
        ),
        (
            vec![("XDG_CURRENT_DESKTOP", "sway")],
            Some(LinuxCompositor::Sway),
        ),
        (vec![("I3SOCK", "/run/i3.sock")], Some(LinuxCompositor::I3)),
        (
            vec![("XDG_SESSION_DESKTOP", "i3")],
            Some(LinuxCompositor::I3),
        ),
        (
            vec![("BSPWM_SOCKET", "/tmp/bspwm-socket")],
            Some(LinuxCompositor::Bspwm),
        ),
        // Ubuntu GNOME sets "ubuntu:GNOME".
        (
            vec![("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")],
            Some(LinuxCompositor::Gnome),
        ),
        (
            vec![("XDG_CURRENT_DESKTOP", "GNOME")],
            Some(LinuxCompositor::Gnome),
        ),
        (
            vec![("XDG_CURRENT_DESKTOP", "KDE")],
            Some(LinuxCompositor::Kde),
        ),
        (
            vec![("KDE_FULL_SESSION", "true")],
            Some(LinuxCompositor::Kde),
        ),
        // Mint Cinnamon reports X-Cinnamon.
        (
            vec![("XDG_CURRENT_DESKTOP", "X-Cinnamon")],
            Some(LinuxCompositor::Cinnamon),
        ),
        (
            vec![("XDG_CURRENT_DESKTOP", "MATE")],
            Some(LinuxCompositor::Mate),
        ),
        (
            vec![("XDG_CURRENT_DESKTOP", "XFCE")],
            Some(LinuxCompositor::Xfce),
        ),
        // Budgie reports "Budgie:GNOME" and uses GNOME's settings daemon.
        (
            vec![("XDG_CURRENT_DESKTOP", "Budgie:GNOME")],
            Some(LinuxCompositor::Gnome),
        ),
        (vec![("XDG_CURRENT_DESKTOP", "LXQt")], None),
        (vec![], None),
    ];
    for (pairs, expected) in cases {
        let got = detect_compositor_from(&env(&pairs));
        assert_eq!(got, expected, "env {pairs:?}");
    }
}

#[test]
fn tiling_socket_beats_gnome_kde_desktop_names() {
    // A Hyprland session nested under / started from a GNOME login must
    // resolve to Hyprland, not GNOME.
    let pairs = vec![
        ("HYPRLAND_INSTANCE_SIGNATURE", "sig"),
        ("XDG_CURRENT_DESKTOP", "GNOME"),
    ];
    assert_eq!(
        detect_compositor_from(&env(&pairs)),
        Some(LinuxCompositor::Hyprland)
    );
    let pairs = vec![("SWAYSOCK", "/run/s"), ("KDE_FULL_SESSION", "true")];
    assert_eq!(
        detect_compositor_from(&env(&pairs)),
        Some(LinuxCompositor::Sway)
    );
}

#[test]
fn sxhkd_stanza_renders_super_combo_and_indented_command() {
    let s = render_sxhkd_stanza(&bind("cmd+shift+'", "/s.sh", "x", false)).unwrap();
    assert_eq!(s, "super + shift + apostrophe\n    '/s.sh'");
    let block = render_sxhkd_block(&[bind("cmd+;", "/a.sh", "home", false)]).unwrap();
    assert!(block.starts_with(HASH_BLOCK_BEGIN));
    assert!(block.contains("super + semicolon\n    '/a.sh'"));
}

#[test]
fn gnome_bindings_use_angle_bracket_modifiers_and_stable_slots() {
    assert_eq!(gnome_binding(&chord("cmd+;")).unwrap(), "<Super>semicolon");
    assert_eq!(
        gnome_binding(&chord("cmd+shift+'")).unwrap(),
        "<Super><Shift>apostrophe"
    );
    let kbs = gnome_keybindings(&[
        bind("cmd+;", "/a.sh", "home", false),
        bind("cmd+scrolllock", "/bad.sh", "bad", false),
        bind("cmd+[", "/b.sh", "proj", false),
    ]);
    assert_eq!(kbs.len(), 2);
    assert_eq!(kbs[0].path, gnome_keybinding_path(0));
    assert_eq!(kbs[1].path, gnome_keybinding_path(1));
    assert_eq!(kbs[0].name, "jcode: home");
    assert_eq!(kbs[1].binding, "<Super>bracketleft");
}

#[test]
fn gnome_list_merge_preserves_foreign_entries_and_replaces_ours() {
    let ours = vec![gnome_keybinding_path(0), gnome_keybinding_path(1)];
    // Empty list spellings.
    assert_eq!(
        merge_gnome_keybinding_list("@as []", &ours),
        format!("['{}', '{}']", ours[0], ours[1])
    );
    assert_eq!(
        merge_gnome_keybinding_list("[]", &ours[..1]),
        format!("['{}']", ours[0])
    );
    // Foreign entries stay; stale jcode slots are dropped before re-adding.
    let current = format!(
        "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/', '{}', '{}']",
        gnome_keybinding_path(0),
        gnome_keybinding_path(7),
    );
    let merged = merge_gnome_keybinding_list(&current, &ours);
    assert!(merged.contains("custom0"));
    assert!(!merged.contains("jcode-launch-7"));
    assert_eq!(merged.matches("jcode-launch-0").count(), 1);
    assert_eq!(merged.matches("jcode-launch-1").count(), 1);
    // Idempotent.
    assert_eq!(merge_gnome_keybinding_list(&merged, &ours), merged);
}

#[test]
fn dconf_keybindings_share_gnome_accelerators_with_slot_names() {
    let kbs = dconf_keybindings(&[
        bind("cmd+;", "/a.sh", "home", false),
        bind("cmd+scrolllock", "/bad.sh", "bad", false),
        bind("cmd+shift+'", "/b.sh", "self-dev", true),
    ]);
    assert_eq!(kbs.len(), 2);
    assert_eq!(kbs[0].slot, "jcode-launch-0");
    assert_eq!(kbs[1].slot, "jcode-launch-1");
    assert_eq!(kbs[0].binding, "<Super>semicolon");
    assert_eq!(kbs[1].binding, "<Super><Shift>apostrophe");
    assert_eq!(kbs[1].name, "jcode: self-dev");
}

#[test]
fn gnome_list_merge_also_handles_cinnamon_slot_names() {
    // Cinnamon's custom-list holds bare slot names, not dconf paths.
    let ours = vec![dconf_slot_name(0), dconf_slot_name(1)];
    let current = "['custom0', 'jcode-launch-0', 'jcode-launch-5']";
    let merged = merge_gnome_keybinding_list(current, &ours);
    assert!(merged.contains("'custom0'"));
    assert!(!merged.contains("jcode-launch-5"));
    assert_eq!(merged.matches("jcode-launch-0").count(), 1);
    assert!(merged.contains("jcode-launch-1"));
    assert_eq!(merge_gnome_keybinding_list(&merged, &ours), merged);
}

#[test]
fn kde_shortcuts_use_meta_and_literal_keys() {
    assert_eq!(kde_shortcut(&chord("cmd+;")).unwrap(), "Meta+;");
    assert_eq!(kde_shortcut(&chord("cmd+shift+'")).unwrap(), "Meta+Shift+'");
    assert_eq!(kde_shortcut(&chord("ctrl+alt+k")).unwrap(), "Ctrl+Alt+K");
    assert!(kde_shortcut(&chord("cmd+scrolllock")).is_none());

    let scs = kde_shortcuts(&[
        bind("cmd+;", "/a.sh", "home", false),
        bind("cmd+shift+'", "/b.sh", "self-dev", true),
    ]);
    assert_eq!(scs.len(), 2);
    assert_eq!(scs[0].desktop_file_name, "jcode-launch-0.desktop");
    assert!(scs[0].desktop_file_body.contains("Exec=/a.sh"));
    assert!(scs[0].desktop_file_body.contains("NoDisplay=true"));
    assert_eq!(scs[1].launch_shortcut, "Meta+Shift+'");
}

#[test]
fn kde_ini_upsert_replaces_our_sections_and_keeps_others() {
    let scs = kde_shortcuts(&[bind("cmd+;", "/a.sh", "home", false)]);
    let current = "[services][firefox.desktop]\n_launch=Meta+F\n\n[services][jcode-launch-0.desktop]\n_launch=Meta+X\n\n[services][jcode-launch-9.desktop]\n_launch=Meta+Y\n";
    let updated = upsert_kde_shortcut_sections(current, &scs);
    assert!(updated.contains("[services][firefox.desktop]"));
    assert!(updated.contains("_launch=Meta+F"));
    assert_eq!(
        updated
            .matches("[services][jcode-launch-0.desktop]")
            .count(),
        1
    );
    assert!(updated.contains("_launch=Meta+;"));
    assert!(!updated.contains("Meta+X"));
    assert!(!updated.contains("jcode-launch-9"));
    // Idempotent.
    assert_eq!(upsert_kde_shortcut_sections(&updated, &scs), updated);
}

#[test]
fn live_socket_beats_stale_desktop_name() {
    // A user who switched from GNOME to Hyprland keeps a live Hyprland
    // instance signature; the stale desktop var must not win.
    let pairs = vec![
        ("HYPRLAND_INSTANCE_SIGNATURE", "sig"),
        ("XDG_CURRENT_DESKTOP", "GNOME"),
    ];
    assert_eq!(
        detect_compositor_from(&env(&pairs)),
        Some(LinuxCompositor::Hyprland)
    );
}

#[test]
fn hyprland_bind_line_maps_cmd_to_super() {
    let line = render_hyprland_bind_line(&bind(
        "cmd+;",
        "/home/u/.jcode/hotkey/launch_jcode_0_cmd_semicolon.sh",
        "jcode",
        false,
    ))
    .unwrap();
    assert_eq!(
        line,
        "bind = SUPER, semicolon, exec, '/home/u/.jcode/hotkey/launch_jcode_0_cmd_semicolon.sh'"
    );

    let shifted = render_hyprland_bind_line(&bind("cmd+shift+'", "/s.sh", "x", true)).unwrap();
    assert!(shifted.starts_with("bind = SUPER SHIFT, apostrophe, exec, "));
}

#[test]
fn sway_bind_line_maps_cmd_to_mod4_and_alt_to_mod1() {
    let line = render_sway_bind_line(&bind("cmd+;", "/s.sh", "jcode", false)).unwrap();
    assert_eq!(
        line,
        "bindsym Mod4+semicolon exec --no-startup-id \"/s.sh\""
    );

    let alt = render_sway_bind_line(&bind("alt+shift+[", "/s.sh", "x", false)).unwrap();
    assert_eq!(
        alt,
        "bindsym Mod1+Shift+bracketleft exec --no-startup-id \"/s.sh\""
    );
}

#[test]
fn unmappable_keys_are_skipped_not_fatal() {
    assert!(xkb_key_name("scrolllock").is_none());
    let block = render_hyprland_block(&[
        bind("cmd+scrolllock", "/a.sh", "a", false),
        bind("cmd+]", "/b.sh", "b", false),
    ])
    .unwrap();
    assert_eq!(block.matches("bind = ").count(), 1);
    assert!(block.contains("bracketright"));
}

#[test]
fn blocks_wrap_sentinels_and_carry_labels() {
    let block = render_hyprland_block(&[
        bind("cmd+;", "/a.sh", "jcode", false),
        bind("cmd+'", "/b.sh", "home", false),
    ])
    .unwrap();
    assert!(block.starts_with(HASH_BLOCK_BEGIN));
    assert!(block.ends_with(HASH_BLOCK_END));
    assert!(block.contains("# jcode: jcode"));
    assert!(block.contains("# jcode: home"));

    let sway = render_sway_block(&[bind("cmd+;", "/a.sh", "jcode", false)]).unwrap();
    assert!(sway.starts_with(HASH_BLOCK_BEGIN));
    assert!(sway.contains("bindsym Mod4+semicolon"));
}

#[test]
fn render_returns_none_when_nothing_renderable() {
    assert!(render_hyprland_block(&[]).is_none());
    assert!(render_hyprland_block(&[bind("cmd+scrolllock", "/a.sh", "a", false)]).is_none());
}

#[test]
fn splice_appends_then_replaces_idempotently() {
    let cfg = "# my config\nbind = SUPER, Q, killactive\n";
    let block_v1 = render_hyprland_block(&[bind("cmd+;", "/a.sh", "a", false)]).unwrap();

    let first = splice_flat_managed_block(cfg, &block_v1);
    assert!(first.changed);
    assert!(first.text.contains(HASH_BLOCK_BEGIN));
    assert!(first.text.contains("bind = SUPER, Q, killactive"));

    // Re-splicing the same block is a no-op.
    let again = splice_flat_managed_block(&first.text, &block_v1);
    assert!(!again.changed);
    assert_eq!(again.text, first.text);

    // A new block replaces the old region in place, exactly once.
    let block_v2 = render_hyprland_block(&[bind("cmd+[", "/b.sh", "b", false)]).unwrap();
    let replaced = splice_flat_managed_block(&first.text, &block_v2);
    assert!(replaced.changed);
    assert_eq!(replaced.text.matches(HASH_BLOCK_BEGIN).count(), 1);
    assert!(replaced.text.contains("/b.sh"));
    assert!(!replaced.text.contains("/a.sh"));
    assert!(replaced.text.contains("bind = SUPER, Q, killactive"));
}

#[test]
fn splice_handles_file_without_trailing_newline() {
    let cfg = "bind = SUPER, Q, killactive";
    let block = render_hyprland_block(&[bind("cmd+;", "/a.sh", "a", false)]).unwrap();
    let res = splice_flat_managed_block(cfg, &block);
    assert!(res.changed);
    assert!(res.text.contains("killactive\n"));
    assert!(res.text.ends_with(&format!("{HASH_BLOCK_END}\n")));
}

#[test]
fn terminal_exec_command_varies_by_terminal() {
    assert_eq!(
        terminal_exec_command("kitty", "/bin/jcode", "cmd+;", false),
        "'kitty' '/bin/jcode' '--spawn-hotkey' 'cmd+;'"
    );
    assert_eq!(
        terminal_exec_command("alacritty", "/bin/jcode", "cmd+shift+'", true),
        r#"'alacritty' '-e' '/bin/jcode' '--spawn-hotkey' 'cmd+shift+'\''' 'self-dev'"#
    );
    assert_eq!(
        terminal_exec_command("wezterm", "/bin/jcode", "cmd+;", false),
        "'wezterm' 'start' '--' '/bin/jcode' '--spawn-hotkey' 'cmd+;'"
    );
    assert_eq!(
        terminal_exec_command("foot", "/bin/jcode", "cmd+;", false),
        "'foot' '/bin/jcode' '--spawn-hotkey' 'cmd+;'"
    );
    // Full paths keep the path but dispatch on the basename.
    assert_eq!(
        terminal_exec_command("/usr/bin/ghostty", "/bin/jcode", "cmd+;", false),
        "'/usr/bin/ghostty' '-e' '/bin/jcode' '--spawn-hotkey' 'cmd+;'"
    );
}
