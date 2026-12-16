//! Purpose: Forward native Windows arguments and stdio to the Python Claude fixture.
//! Invariants: The executable directory scopes fixture state and argv logging. The launcher propagates the child exit code or falls back to 1.
//! Outbound module/file tree:
//! crates/jcode-provider-claude-code-runtime/tests/cases/windows_launcher.rs
//! ├── crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
//! ├── external: python [test]
//! └── external: std [test]
use std::{env, process};

fn main() -> std::io::Result<()> {
    let exe = env::current_exe()?;
    let root = exe.parent().unwrap();
    let status = process::Command::new("python")
        .arg("-X")
        .arg("utf8")
        .arg(root.join("fake_claude.py"))
        .args(env::args_os().skip(1))
        .env("FAKE_CLAUDE_STATE", root)
        .env("FAKE_CLAUDE_LOG", root.join("argv.log"))
        .status()?;
    process::exit(status.code().unwrap_or(1))
}
