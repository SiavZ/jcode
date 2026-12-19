// Purpose: Exercise binding translation, quoting, splice placement and malformed KDL inputs.
// Invariants: Check stable repeated updates and preservation of surrounding user configuration.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux_niri/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-setup-hints/src/linux_niri_fuzz_corpus.txt
// └── external: Niri [test]
use super::*;

fn chord(s: &str) -> KeyChord {
    KeyChord::parse(s).unwrap()
}

fn hk(chord_str: &str, dir: &str, label: &str, self_dev: bool) -> NiriHotkey {
    NiriHotkey {
        chord: chord(chord_str),
        dir: dir.to_string(),
        label: label.to_string(),
        self_dev,
    }
}

#[test]
fn maps_common_chords_to_niri_syntax() {
    // cmd maps to Super on Linux.
    assert_eq!(
        chord_to_niri_bind(&chord("cmd+;")).unwrap(),
        "Super+Semicolon"
    );
    assert_eq!(
        chord_to_niri_bind(&chord("cmd+shift+'")).unwrap(),
        "Super+Shift+Apostrophe"
    );
    assert_eq!(
        chord_to_niri_bind(&chord("alt+[")).unwrap(),
        "Alt+bracketleft"
    );
    assert_eq!(
        chord_to_niri_bind(&chord("ctrl+\\")).unwrap(),
        "Ctrl+backslash"
    );
    assert_eq!(chord_to_niri_bind(&chord("alt+b")).unwrap(), "Alt+b");
}

#[test]
fn rejects_unmappable_keys() {
    // An empty/odd token has no niri name.
    assert!(niri_key_name("scrolllock").is_none());
}

#[test]
fn renders_bind_line_with_cd_and_terminal() {
    let line = render_niri_bind_line(
        &hk("alt+;", "/home/jeremy/jcode", "jcode", true),
        "/home/jeremy/.local/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    assert!(line.contains("Alt+Semicolon"));
    assert!(line.contains("self-dev"));
    assert!(line.contains("hotkey-overlay-title=\"jcode: jcode (self-dev)\""));
    assert!(line.contains("spawn \"sh\" \"-c\""));
    assert!(line.contains("/home/jeremy/jcode"));
    assert!(line.starts_with("    "));
}

#[test]
fn render_block_wraps_sentinels() {
    let block = render_niri_block(
        &[
            hk("alt+;", "/home/u", "home", false),
            hk("alt+'", "/home/u/proj", "proj", false),
        ],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    assert!(block.starts_with("    // >>> jcode launch hotkeys (managed) >>>"));
    assert!(
        block
            .trim_end()
            .ends_with("// <<< jcode launch hotkeys (managed) <<<")
    );
    assert_eq!(block.matches("spawn \"sh\"").count(), 2);
}

#[test]
fn splice_inserts_into_existing_binds_block() {
    let cfg = "binds {\n    Alt+Tab { focus-window-previous; }\n}\n";
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let res = splice_managed_block(cfg, &block);
    assert!(res.changed);
    assert!(res.text.contains(NIRI_BLOCK_BEGIN));
    assert!(res.text.contains("Alt+Tab { focus-window-previous; }"));
    // Managed block sits after the binds { line.
    let binds_idx = res.text.find("binds {").unwrap();
    let begin_idx = res.text.find(NIRI_BLOCK_BEGIN).unwrap();
    assert!(begin_idx > binds_idx);
}

#[test]
fn splice_replaces_existing_managed_region_in_place() {
    let block_v1 = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let cfg = format!("binds {{\n{block_v1}\n    Alt+Tab {{ focus-window-previous; }}\n}}\n");

    let block_v2 = render_niri_block(
        &[hk("alt+;", "/home/u/newproj", "newproj", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let res = splice_managed_block(&cfg, &block_v2);
    assert!(res.changed);
    // Only one managed region.
    assert_eq!(res.text.matches(NIRI_BLOCK_BEGIN).count(), 1);
    assert!(res.text.contains("newproj"));
    assert!(!res.text.contains("\"home\""));
    // Untouched bind preserved.
    assert!(res.text.contains("Alt+Tab { focus-window-previous; }"));
}

#[test]
fn splice_is_idempotent() {
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let cfg = "binds {\n    Alt+Tab { focus-window-previous; }\n}\n";
    let first = splice_managed_block(cfg, &block);
    let second = splice_managed_block(&first.text, &block);
    assert!(!second.changed);
    assert_eq!(first.text, second.text);
}

#[test]
fn splice_appends_binds_block_when_missing() {
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let cfg = "// no binds here\noutput \"eDP-1\" {}\n";
    let res = splice_managed_block(cfg, &block);
    assert!(res.changed);
    assert!(res.text.contains("binds {"));
    assert!(res.text.contains(NIRI_BLOCK_BEGIN));
}

#[test]
fn splice_skips_nested_binds_and_appends_a_top_level_block() {
    // Regression for #719: a nested `recent-windows.binds` node only accepts
    // next-window/previous-window, so niri rejects an injected `spawn` there.
    let cfg = "recent-windows {\n    binds {\n        Mod+Tab { next-window; }\n    }\n}\n\ninclude \"binds.kdl\"\n";
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let res = splice_managed_block(cfg, &block);
    assert!(res.changed);

    let begin_idx = res.text.find(NIRI_BLOCK_BEGIN).unwrap();
    let nested_close = res.text.find("Mod+Tab").unwrap();
    assert!(
        begin_idx > nested_close,
        "managed block landed inside recent-windows:\n{}",
        res.text
    );
    assert!(res.text.contains("Mod+Tab { next-window; }"));
    // Depth 0 at the managed block means it is a top-level binds node.
    assert_eq!(brace_depth_before(&res.text, begin_idx), 1);
}

#[test]
fn splice_prefers_a_top_level_binds_block_over_an_earlier_nested_one() {
    let cfg = "recent-windows {\n    binds {\n        Mod+Tab { next-window; }\n    }\n}\n\nbinds {\n    Alt+Tab { focus-window-previous; }\n}\n";
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let res = splice_managed_block(cfg, &block);
    let begin_idx = res.text.find(NIRI_BLOCK_BEGIN).unwrap();
    let top_binds = res.text.find("Alt+Tab").unwrap();
    assert!(begin_idx < top_binds, "{}", res.text);
    assert!(begin_idx > res.text.find("Mod+Tab").unwrap());
}

#[test]
fn splice_relocates_a_managed_block_previously_written_into_a_nested_node() {
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "        ",
    )
    .unwrap();
    // Simulate the broken v1 output: managed region inside recent-windows.
    let broken = format!(
        "recent-windows {{\n    binds {{\n{block}\n        Mod+Tab {{ next-window; }}\n    }}\n}}\n"
    );
    let fixed_block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();
    let res = splice_managed_block(&broken, &fixed_block);
    assert!(res.changed);
    assert_eq!(
        res.text.matches(NIRI_BLOCK_BEGIN).count(),
        1,
        "managed region duplicated:\n{}",
        res.text
    );
    let begin_idx = res.text.find(NIRI_BLOCK_BEGIN).unwrap();
    assert!(
        begin_idx > res.text.find("Mod+Tab").unwrap(),
        "still nested:\n{}",
        res.text
    );
    assert!(res.text.contains("Mod+Tab { next-window; }"));
}

/// End-to-end guard for #719: feed the spliced config to the real `niri`
/// parser. The unit tests above assert *where* the block lands; only niri
/// itself can confirm the result is a config it will actually load, which
/// is the property the reporter cared about.
///
/// Skipped when niri is not installed, so this stays a bonus signal in CI
/// while being a hard check on a niri machine.
#[test]
fn spliced_config_is_accepted_by_the_real_niri_parser() {
    if jcode_env::command("niri")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping: niri not installed");
        return;
    }

    let block = render_niri_block(
        &[hk("cmd+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();

    // Each of these is accepted by real niri on its own, and each stresses a
    // different part of the insert-point scan.
    let originals = [
        // Nested compositor binds before the real one (the reported bug).
        "recent-windows {\n    binds {\n        Mod+Tab { next-window; }\n    }\n}\n\nbinds {\n    Mod+Return { spawn \"kitty\"; }\n}\n",
        // Unbalanced brace inside a block comment.
        "/* TODO: revisit the { nesting here */\nbinds {\n    Mod+Return { spawn \"kitty\"; }\n}\n",
        // Brace inside a quoted string.
        "binds {\n    Mod+Return { spawn \"sh\" \"-c\" \"echo { }\"; }\n}\n",
        // Escaped quote then a brace, still inside the string.
        "binds {\n    Mod+Return { spawn \"sh\" \"-c\" \"echo \\\" {\"; }\n}\n",
        // KDL raw string: backslash is not an escape there.
        "binds {\n    Mod+Return { spawn \"sh\" \"-c\" r#\"echo { path\\\"#; }\n}\n",
        // No binds node at all: one must be appended.
        "output \"eDP-1\" {\n    scale 2\n}\n",
    ];

    let dir = std::env::temp_dir().join(format!("jcode-niri-719-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    for (idx, original) in originals.iter().enumerate() {
        let spliced = splice_managed_block(original, &block).text;
        let path = dir.join(format!("config-{idx}.kdl"));
        std::fs::write(&path, &spliced).unwrap();

        let out = jcode_env::command("niri")
            .arg("validate")
            .arg("--config")
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);

        assert!(
            out.status.success(),
            "niri rejected the spliced config (case {idx}):\n{}\n--- config ---\n{spliced}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = std::fs::remove_dir(&dir);
}

/// KDL block comments (`/* */`) may contain *unbalanced* braces, and real
/// niri accepts that. The depth scanner only understood `//` line comments,
/// so a single stray `{` in a block comment made every following node look
/// nested, and the genuine top-level `binds` node was skipped.
///
/// Found by probing real niri for constructs the scanner had not been
/// written against, rather than by re-testing what it already handled.
#[test]
fn unbalanced_braces_in_a_block_comment_do_not_hide_the_binds_node() {
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();

    let cfg =
        "/* TODO: revisit the { nesting here */\nbinds {\n    Mod+Return { spawn \"kitty\"; }\n}\n";
    let res = splice_managed_block(cfg, &block);

    assert_eq!(
        res.text.matches("binds {").count(),
        1,
        "appended a duplicate binds node instead of using the real one:\n{}",
        res.text
    );
    let begin = res.text.find(NIRI_BLOCK_BEGIN).unwrap();
    let binds = res.text.find("binds {").unwrap();
    assert!(
        begin > binds,
        "managed block landed outside the binds node:\n{}",
        res.text
    );
    assert!(
        res.text.contains("Mod+Return"),
        "existing bind was lost:\n{}",
        res.text
    );
}

/// Differential fuzz against real niri (refs #719).
///
/// The unit tests above check configs I thought of, which is exactly how the
/// block-comment bug survived the first fix. This instead uses niri itself as
/// the oracle: for every generated config that niri accepts, the config must
/// still be accepted after jcode splices its managed block in, and the block
/// must land in a real top-level `binds` node.
///
/// The corpus lives beside this file so the test is hermetic and fast; the
/// generator that produced it (and confirmed each input is niri-valid) is
/// recorded in the commit that added it.
#[test]
fn fuzz_corpus_stays_valid_after_splicing() {
    if jcode_env::command("niri")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping: niri not installed");
        return;
    }
    let corpus = include_str!("../linux_niri_fuzz_corpus.txt");
    let block = render_niri_block(
        &[hk("alt+;", "/home/u", "home", false)],
        "/bin/jcode",
        "kitty",
        "    ",
    )
    .unwrap();

    let dir = std::env::temp_dir().join(format!("jcode-niri-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let mut checked = 0usize;
    for (idx, case) in corpus.split("\u{1}").enumerate() {
        let case = case.trim_matches('\n');
        if case.is_empty() {
            continue;
        }
        let spliced = splice_managed_block(case, &block).text;
        let path = dir.join(format!("fuzz-{idx}.kdl"));
        std::fs::write(&path, &spliced).unwrap();
        let out = jcode_env::command("niri")
            .arg("validate")
            .arg("--config")
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            out.status.success(),
            "niri rejected a spliced config that it accepted before (case {idx}):\n{}\n--- original ---\n{case}\n--- spliced ---\n{spliced}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            spliced.contains(NIRI_BLOCK_BEGIN),
            "managed block missing entirely (case {idx}):\n{spliced}"
        );
        checked += 1;
    }
    let _ = std::fs::remove_dir(&dir);
    assert!(
        checked > 100,
        "corpus too small to be meaningful: {checked}"
    );
}

#[test]
fn brace_depth_ignores_braces_in_strings_and_comments() {
    let cfg = "a \"{{{\" // }}}\n{\n";
    assert_eq!(brace_depth_before(cfg, cfg.len()), 1);
}

#[test]
fn shell_command_cds_and_self_devs() {
    let s = launch_shell_command("/bin/jcode", "kitty", "/home/u/proj", "cmd+shift+'", true);
    assert!(s.contains("cd '/home/u/proj'"));
    assert!(s.contains("exec 'kitty' '/bin/jcode' --spawn-hotkey"));
    assert!(s.contains("'cmd+shift+'\\''' self-dev"));
    assert!(s.contains("\"$HOME\""));
}
