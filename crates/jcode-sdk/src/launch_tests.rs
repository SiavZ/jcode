// Purpose: Check bundled bridge selection, executable suffixes and relative home resolution.
// Invariants: Child working directory changes do not reinterpret a relative global home.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[cfg(unix)]
#[test]
fn menubar_check_uses_the_packaged_companion_in_probe_mode() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("Jcode Desktop.app/Contents/MacOS/jcode");
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::write(&binary, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(check_menubar(&binary).unwrap().success());
    assert_eq!(
        fs::read_to_string(binary.with_extension("args")).unwrap(),
        "--no-selfdev\n--no-update\nmenubar\n--ensure\n"
    );
}

#[test]
fn selected_runtime_bridge_wins_over_stale_standalone() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("jcode");
    let standalone = root.path().join("jcode-harness-api-bridge");
    fs::write(&standalone, b"obsolete bridge").unwrap();
    // An explicit command can also be a bare name resolved through PATH.
    assert_eq!(
        shared_bridge_launch(&runtime, &standalone, true, true),
        (runtime.as_path(), &["api-bridge"][..])
    );
    fs::write(&runtime, b"current runtime").unwrap();
    assert_eq!(
        shared_bridge_launch(&runtime, &standalone, false, true),
        (runtime.as_path(), &["api-bridge"][..])
    );
}

/// Regression: Desktop 0.6.6-beta.12 on Windows launched `jcode.exe
/// api-bridge`, a subcommand that build does not have, and timed out
/// waiting for the API pipe with the working standalone bridge beside it.
#[test]
fn standalone_bridge_is_used_where_the_cli_cannot_serve_one() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("jcode");
    let standalone = root.path().join("jcode-harness-api-bridge");
    fs::write(&runtime, b"runtime without api-bridge").unwrap();
    fs::write(&standalone, b"packaged bridge").unwrap();
    for explicit_runtime in [true, false] {
        assert_eq!(
            shared_bridge_launch(&runtime, &standalone, explicit_runtime, false),
            (standalone.as_path(), &[][..])
        );
    }
    // With no standalone packaged there is nothing better to try.
    fs::remove_file(&standalone).unwrap();
    assert_eq!(
        shared_bridge_launch(&runtime, &standalone, true, false),
        (runtime.as_path(), &["api-bridge"][..])
    );
}

#[test]
fn standalone_only_bundle_and_path_runtime_remain_supported() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("jcode");
    let standalone = root.path().join("jcode-harness-api-bridge");
    assert_eq!(
        shared_bridge_launch(&runtime, &standalone, false, true),
        (runtime.as_path(), &["api-bridge"][..])
    );
    fs::write(&standalone, b"standalone-only bundle").unwrap();
    assert_eq!(
        shared_bridge_launch(&runtime, &standalone, false, true),
        (standalone.as_path(), &[][..])
    );
}

#[test]
fn sibling_executable_uses_platform_suffix_in_bundle_with_spaces() {
    let root = tempfile::tempdir().unwrap();
    let bundle = root.path().join("Jcode package with spaces 雪");
    fs::create_dir(&bundle).unwrap();
    let current = bundle.join(format!("jcode-desktop{}", std::env::consts::EXE_SUFFIX));
    for name in ["jcode", "jcode-harness-api-bridge"] {
        let companion = bundle.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        fs::write(&companion, b"test executable").unwrap();
        assert_eq!(sibling_exe_next_to(Some(&current), name), companion);
    }
}

#[test]
fn sibling_executable_fallback_uses_platform_suffix() {
    let root = tempfile::tempdir().unwrap();
    let current = root.path().join("jcode-desktop");
    for name in ["jcode", "jcode-harness-api-bridge"] {
        let expected = PathBuf::from(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(sibling_exe_next_to(None, name), expected);
        assert_eq!(sibling_exe_next_to(Some(&current), name), expected);
        fs::create_dir(root.path().join(&expected)).unwrap();
        assert_eq!(sibling_exe_next_to(Some(&current), name), expected);
    }
}

#[cfg(unix)]
#[test]
fn relative_global_home_uses_launcher_working_directory() {
    const ROOT: &str = "JCODE_SDK_RELATIVE_HOME_TEST_ROOT";
    if let Some(root) = jcode_env::var_os(ROOT) {
        let root = fs::canonicalize(root).unwrap();
        let binary = root.join("capture-home");
        let captured = root.join("captured-home");
        fs::create_dir(root.join("parent")).unwrap();
        fs::write(root.join("parent/config.toml"), "private settings").unwrap();
        fs::create_dir(root.join("state")).unwrap();
        fs::create_dir(root.join("elsewhere")).unwrap();
        fs::write(root.join("state/config.toml"), "shared settings").unwrap();
        super::write_fake_runtime(
            &binary,
            "printf '%s\\n' \"$JCODE_GLOBAL_HOME\" > \"$CAPTURE_PATH\"\ncat \"$JCODE_GLOBAL_HOME/config.toml\" >> \"$CAPTURE_PATH\"\nexit 1",
        );
        let mut options = LaunchOptions {
            jcode_home: Some(root.join("instance")),
            working_dir: Some(root.join("elsewhere")),
            inherit_logins: true,
            binary: Some(binary),
            startup_timeout: Duration::from_secs(2),
            ..LaunchOptions::default()
        };
        options.env.insert(
            OsString::from("CAPTURE_PATH"),
            captured.as_os_str().to_owned(),
        );
        assert!(launch_instance(&options).is_err());
        assert_eq!(
            fs::read_to_string(root.join("instance/config.toml")).unwrap(),
            if jcode_env::var_os("JCODE_GLOBAL_HOME").is_some() {
                "private settings"
            } else {
                "shared settings"
            }
        );
        assert_eq!(
            fs::read_to_string(captured).unwrap(),
            format!("{}\nshared settings", root.join("state").display())
        );
        return;
    }
    for nested in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut command = jcode_env::command(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "launch::executable_tests::relative_global_home_uses_launcher_working_directory",
                "--nocapture",
            ])
            .current_dir(root.path())
            .env(ROOT, root.path())
            .env("HOME", root.path())
            .env("JCODE_HOME", if nested { "./parent" } else { "./state" })
            .env_remove("JCODE_GLOBAL_HOME");
        if nested {
            command.env("JCODE_GLOBAL_HOME", "./state");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "nested={nested}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(root.path().join("captured-home").is_file());
    }
}
