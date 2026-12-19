// Purpose: Verify default and custom launch plans, shell snippets and directory resolution.
// Invariants: Exercise quoting, dynamic targets and collision handling without registering global shortcuts.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/launch_hotkeys/tests.rs
// ├── crates/jcode-config-types/src/lib.rs
// └── crates/jcode-setup-hints/src/launch_hotkeys.rs
use super::*;

fn cfg(entries: Vec<LaunchHotkeyEntry>) -> LaunchHotkeysConfig {
    LaunchHotkeysConfig {
        enabled: Some(true),
        entries,
        imported: true,
    }
}

#[test]
fn empty_config_reproduces_three_builtins() {
    let resolved = resolve_launch_hotkeys(
        &LaunchHotkeysConfig::default(),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    assert_eq!(resolved.len(), 3);
    assert_eq!(resolved[0].chord, "cmd+;");
    assert!(resolved[0].cd_prefix.contains("cd \"$HOME\""));
    assert!(resolved[0].args.is_empty());
    assert_eq!(resolved[1].chord, "cmd+'");
    assert!(resolved[1].cd_prefix.contains("/last_dir"));
    assert_eq!(resolved[2].chord, "cmd+shift+'");
    assert!(resolved[2].cd_prefix.contains("/last_repo"));
    assert_eq!(resolved[2].args, vec!["self-dev".to_string()]);
}

#[test]
fn fixed_dir_entry_cds_to_path_with_home_fallback() {
    let resolved = resolve_launch_hotkeys(
        &cfg(vec![LaunchHotkeyEntry {
            chord: "cmd+[".to_string(),
            dir: "/Users/jeremy/proj".to_string(),
            label: "proj".to_string(),
            self_dev: false,
        }]),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].chord, "cmd+[");
    assert!(resolved[0].cd_prefix.contains("/Users/jeremy/proj"));
    assert!(resolved[0].cd_prefix.contains("cd \"$HOME\""));
    assert_eq!(resolved[0].label, "proj");
}

#[test]
fn duplicate_chords_keep_first() {
    let resolved = resolve_launch_hotkeys(
        &cfg(vec![
            LaunchHotkeyEntry {
                chord: "cmd+[".to_string(),
                dir: "/a".to_string(),
                label: String::new(),
                self_dev: false,
            },
            LaunchHotkeyEntry {
                chord: "cmd+[".to_string(),
                dir: "/b".to_string(),
                label: String::new(),
                self_dev: false,
            },
        ]),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    assert_eq!(resolved.len(), 1);
    assert!(resolved[0].cd_prefix.contains("/a"));
}

#[test]
fn invalid_chord_is_skipped() {
    let resolved = resolve_launch_hotkeys(
        &cfg(vec![
            LaunchHotkeyEntry {
                chord: "none".to_string(),
                dir: "/a".to_string(),
                label: String::new(),
                self_dev: false,
            },
            LaunchHotkeyEntry {
                chord: "cmd+]".to_string(),
                dir: "/b".to_string(),
                label: String::new(),
                self_dev: false,
            },
        ]),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].chord, "cmd+]");
}

#[test]
fn script_names_are_unique_and_safe() {
    let resolved = resolve_launch_hotkeys(
        &cfg(vec![
            LaunchHotkeyEntry {
                chord: "cmd+[".to_string(),
                dir: "/a".to_string(),
                label: String::new(),
                self_dev: false,
            },
            LaunchHotkeyEntry {
                chord: "cmd+]".to_string(),
                dir: "/b".to_string(),
                label: String::new(),
                self_dev: false,
            },
            LaunchHotkeyEntry {
                chord: "cmd+\\".to_string(),
                dir: "/c".to_string(),
                label: String::new(),
                self_dev: false,
            },
        ]),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    let names: Vec<&str> = resolved
        .iter()
        .map(|r| r.script_file_name.as_str())
        .collect();
    assert_eq!(names.len(), 3);
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 3, "script names must be unique: {names:?}");
    for n in &names {
        assert!(n.ends_with(".sh"));
        assert!(!n.contains(['[', ']', '\\', '/', ';', '\'']));
    }
}

#[test]
fn shell_command_includes_cd_and_exe() {
    let resolved = resolve_launch_hotkeys(
        &cfg(vec![LaunchHotkeyEntry {
            chord: "cmd+[".to_string(),
            dir: "/Users/jeremy/proj".to_string(),
            label: "proj".to_string(),
            self_dev: false,
        }]),
        "/bin/jcode",
        "/last_dir",
        "/last_repo",
    );
    let cmd = shell_command_for(&resolved[0], "/bin/jcode");
    assert!(cmd.contains("/Users/jeremy/proj"));
    assert!(cmd.contains("/bin/jcode"));
}
