// Purpose: Read the trace flag and capture Git branch and revision for a working directory.
// Invariants: Run Git in the requested directory and tolerate unavailable repository metadata.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: git [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use crate::session::GitState;
use std::path::Path;

pub(super) fn trace_enabled() -> bool {
    match jcode_env::var("JCODE_TRACE") {
        Ok(value) => {
            let value = value.trim();
            !value.is_empty() && value != "0" && value.to_lowercase() != "false"
        }
        Err(_) => false,
    }
}

pub(super) fn git_state_for_dir(dir: &Path) -> Option<GitState> {
    let root = git_output(dir, &["rev-parse", "--show-toplevel"])?;
    let head = git_output(dir, &["rev-parse", "HEAD"]);
    let branch = git_output(dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let dirty = git_output(dir, &["status", "--porcelain"]).map(|out| !out.is_empty());

    Some(GitState {
        root,
        head,
        branch,
        dirty,
    })
}

fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
    let output = jcode_env::command("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
