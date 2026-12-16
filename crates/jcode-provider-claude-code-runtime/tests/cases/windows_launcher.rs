//! Purpose: Forward native Windows arguments and stdio to the Python Claude fixture.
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
