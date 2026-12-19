// Purpose: Create temporary Jcode markers or a real repository with one tracked revision.
// Invariants: Confine Git configuration and writes to the temporary repository and return the owning directory handle.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/repository_fixtures.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: git [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/repository_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
pub(super) fn create_jcode_repo_fixture() -> tempfile::TempDir {
    let temp = tempfile::TempDir::new().expect("temp repo");
    std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"jcode\"\nversion = \"0.1.0\"\n",
    )
    .expect("cargo toml");
    temp
}

pub(super) fn create_real_git_repo_fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_env::command("git")
        .args(["init"])
        .current_dir(temp.path())
        .output()
        .expect("git init");
    jcode_env::command("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(temp.path())
        .output()
        .expect("git config email");
    jcode_env::command("git")
        .args(["config", "user.name", "Test User"])
        .current_dir(temp.path())
        .output()
        .expect("git config name");
    std::fs::write(temp.path().join("tracked.txt"), "before\n").expect("write tracked file");
    jcode_env::command("git")
        .args(["add", "tracked.txt"])
        .current_dir(temp.path())
        .output()
        .expect("git add");
    jcode_env::command("git")
        .args(["commit", "-m", "init"])
        .current_dir(temp.path())
        .output()
        .expect("git commit");
    temp
}
