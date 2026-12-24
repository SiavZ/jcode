// Purpose: Check that a jcode with a private home leaves the hotkey LaunchAgent of the user alone.
// Invariants: Only a stub launchctl and a temporary HOME are used, in a child process.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/setup_hints_tests/launch_agent.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

/// F-B6-10: the LaunchAgent belongs to the user's own jcode. A jcode that runs
/// with a private home starts, migrates or stops nothing.
#[test]
fn sandboxed_start_leaves_the_users_hotkey_agent_alone() {
    use std::os::unix::fs::PermissionsExt;
    const CHILD: &str = "JCODE_HOTKEY_AGENT_CHILD";
    // The listener finds the agent through HOME and launchctl through PATH.
    if jcode_env::var_os(CHILD).is_some() {
        let mut state = SetupHintsState::default();
        startup::refresh_macos_hotkey_listener(&mut state);
        assert!(!state.hotkey_configured);
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let launchctl = bin.join("launchctl");
    std::fs::write(
        &launchctl,
        "#!/bin/sh\necho \"$@\" >> \"$HOME/launchctl.log\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let test = std::thread::current().name().unwrap().to_owned();
    let child = jcode_env::command(std::env::current_exe().unwrap())
        .args([&test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env_remove("JCODE_TEST_SESSION")
        .env("HOME", temp.path())
        .env("JCODE_HOME", temp.path().join("private"))
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    let calls = std::fs::read_to_string(temp.path().join("launchctl.log")).unwrap_or_default();
    assert_eq!(calls, "", "a private jcode changed the user's agent");
    assert!(
        !temp
            .path()
            .join("Library/LaunchAgents/com.jcode.hotkey.plist")
            .exists()
    );
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
}
