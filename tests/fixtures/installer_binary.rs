// Purpose: Simulate version reporting and stable build publication in isolated Windows installer tests.
// Invariants: Reject a changed payload for an installed version before updating channel copies and the launcher.
// Outbound module/file tree:
// tests/fixtures/installer_binary.rs
// └── external: std [test]
// Inbound consuming file tree:
// tests/fixtures/installer_binary.rs
// └── none
//! Executable publication contract used by the isolated Windows installer tests.
//! No network, user PATH writes, daemon control, or production locking is simulated.
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args == ["--version"] {
        println!("jcode 0.0.{}-eval", if cfg!(fixture_v2) { 2 } else { 1 });
        return Ok(());
    }
    if args.first().map(String::as_str) != Some("--no-update")
        || args.get(1).map(String::as_str) != Some("publish-build")
    {
        return Err(format!("unexpected fixture command: {args:?}").into());
    }
    let option = |key: &str| -> Result<&str, Box<dyn std::error::Error>> {
        let index = args
            .iter()
            .position(|arg| arg == key)
            .ok_or("missing option")?;
        Ok(args.get(index + 1).ok_or("missing value")?.as_str())
    };
    let source = PathBuf::from(option("--source")?).join("jcode.exe");
    let version = option("--version")?;
    let channel = option("--channel")?;
    if channel != "stable" {
        return Err("Windows installer must publish stable".into());
    }
    let builds = match env::var_os("JCODE_HOME") {
        Some(home) => PathBuf::from(home).join("builds"),
        None => {
            PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA")?).join("jcode/builds")
        }
    };
    let dest = builds.join("versions").join(version);
    fs::create_dir_all(&dest)?;
    let installed = dest.join("jcode.exe");
    if installed.exists() {
        if fs::read(&source)? != fs::read(&installed)? {
            return Err("different payload for installed version".into());
        }
    } else {
        fs::copy(&source, &installed)?;
    }
    for channel in ["stable", "current", "shared-server"] {
        let dir = builds.join(channel);
        fs::create_dir_all(&dir)?;
        fs::copy(&installed, dir.join("jcode.exe"))?;
        fs::write(
            builds.join(format!("{channel}-version")),
            format!("{version}\n"),
        )?;
    }
    let launcher = PathBuf::from(option("--launcher")?);
    fs::create_dir_all(launcher.parent().ok_or("launcher parent")?)?;
    fs::copy(&installed, launcher)?;
    Ok(())
}
