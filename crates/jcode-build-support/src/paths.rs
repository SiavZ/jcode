// Purpose: Locate repositories and payloads and construct platform-specific self-development build commands.
// Invariants: Accept worktree git files and resolve a small wrapper only when it has one matching payload file.
// Outbound module/file tree:
// crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/paths/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: git [runtime]
// ├── external: std [runtime]
// └── scripts/dev_cargo.sh
// Inbound consuming file tree:
// crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/overlay_tests.rs
// ├── crates/jcode-build-support/src/paths/tests.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/publication/tests/processes.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/tests/reload.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
use super::{SelfDevBuildCommand, SelfDevBuildTarget};
use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Get the jcode repository directory
pub fn get_repo_dir() -> Option<PathBuf> {
    if let Ok(path) = jcode_env::var("JCODE_REPO_DIR") {
        let path = PathBuf::from(path);
        if is_jcode_repo(&path) {
            return Some(path);
        }
    }

    // First try: compile-time directory
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let path = PathBuf::from(manifest_dir);
    if let Some(repo) = find_repo_in_ancestors(&path) {
        return Some(repo);
    }

    // Fallback: check relative to executable
    if let Ok(exe) = std::env::current_exe() {
        // Assume structure: repo/target/<profile>/<binary> (platform-specific executable name)
        if let Some(repo) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            && is_jcode_repo(repo)
        {
            return Some(repo.to_path_buf());
        }
    }

    // Final fallback: search upward from current working directory.
    // This matters for self-dev sessions launched from the repo but running
    // from an installed canary/stable binary whose current_exe() is outside
    // the source tree.
    if let Ok(cwd) = std::env::current_dir()
        && let Some(repo) = find_repo_in_ancestors(&cwd)
    {
        return Some(repo);
    }

    None
}

pub fn find_repo_in_ancestors(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        if is_jcode_repo(dir) {
            return Some(dir.to_path_buf());
        }
    }
    None
}

pub fn binary_stem() -> &'static str {
    "jcode"
}

pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "jcode.exe"
    } else {
        binary_stem()
    }
}

pub const SELFDEV_CARGO_PROFILE: &str = "selfdev";

/// Resolve a channel/launcher binary path to the file that actually runs.
///
/// Release archives install a tiny `jcode` wrapper script alongside the real
/// `jcode-<platform>.bin` payload (the wrapper sets `LD_LIBRARY_PATH` and execs
/// the payload). Channel symlinks point at the wrapper and reload/exec must
/// keep using the wrapper, but the *running process* (`current_exe()`) is the
/// payload. Any "is the candidate the same/newer binary than the running one?"
/// comparison must therefore compare payloads. Comparing the wrapper against
/// the payload compares two different files with unrelated mtimes, which made
/// `server_has_newer_binary()` report a phantom update forever and locked
/// post-`/update` sessions into an infinite reload loop.
///
/// Returns the canonicalized payload path when `path` resolves to a wrapper
/// script with a unique sibling `<stem>-*.bin` payload; otherwise returns the
/// canonicalized input path.
/// True when `path` is a system dynamic linker (e.g. `ld-linux-aarch64.so.1`,
/// `ld-musl-aarch64.so.1`, `linker64`) rather than the jcode executable itself.
///
/// On Android/Termux, launching a glibc binary through the dynamic loader
/// (`ld-linux-aarch64.so.1 /path/to/jcode` or `grun`) makes `/proc/self/exe`
/// (`std::env::current_exe()`) point at the system loader. Its mtime is the
/// package install time, so comparing it against the installed `jcode` binary
/// makes freshness checks report a phantom update forever.
pub fn is_dynamic_loader_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.starts_with("ld-linux")
        || name.starts_with("ld-musl")
        || name == "linker"
        || name == "linker64"
}

pub fn resolve_binary_payload(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    wrapper_payload_sibling(&canonical).unwrap_or(canonical)
}

fn wrapper_payload_sibling(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    // Wrapper scripts are a few hundred bytes; real binaries are tens of MB.
    // The size gate keeps us from reading a large binary just to check "#!".
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    let mut prefix = [0u8; 2];
    {
        use std::io::Read;
        let mut file = std::fs::File::open(path).ok()?;
        file.read_exact(&mut prefix).ok()?;
    }
    if &prefix != b"#!" {
        return None;
    }
    let dir = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    let payload_prefix = format!("{stem}-");
    let mut payload: Option<PathBuf> = None;
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_str()?;
        if name.starts_with(&payload_prefix) && name.ends_with(".bin") {
            if payload.is_some() {
                // Ambiguous: more than one payload candidate. Refuse to guess.
                return None;
            }
            payload = Some(entry.path());
        }
    }
    payload.filter(|p| p.is_file())
}

fn profile_binary_path(repo_dir: &Path, profile: &str) -> PathBuf {
    repo_dir.join("target").join(profile).join(binary_name())
}

pub fn release_binary_path(repo_dir: &Path) -> PathBuf {
    profile_binary_path(repo_dir, "release")
}

pub fn selfdev_binary_path(repo_dir: &Path) -> PathBuf {
    profile_binary_path(repo_dir, SELFDEV_CARGO_PROFILE)
}

pub(super) fn binary_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
}

pub(super) fn newest_existing_binary(
    candidates: Vec<(PathBuf, &'static str)>,
) -> Option<(PathBuf, &'static str)> {
    candidates
        .into_iter()
        .filter(|(path, _)| path.exists())
        .max_by_key(|(path, _)| binary_mtime(path))
}

pub fn selfdev_build_command(repo_dir: &Path) -> SelfDevBuildCommand {
    selfdev_build_command_for_target(repo_dir, SelfDevBuildTarget::Auto)
}

pub fn selfdev_build_command_for_target(
    repo_dir: &Path,
    target: SelfDevBuildTarget,
) -> SelfDevBuildCommand {
    selfdev_build_command_for_target_on_platform(repo_dir, target, cfg!(windows))
}

fn selfdev_build_command_for_target_on_platform(
    repo_dir: &Path,
    target: SelfDevBuildTarget,
    is_windows: bool,
) -> SelfDevBuildCommand {
    let target = match target {
        SelfDevBuildTarget::Auto => infer_selfdev_build_target(repo_dir),
        explicit => explicit,
    };
    let specs = match target {
        SelfDevBuildTarget::Tui => vec![("jcode", "jcode")],
        SelfDevBuildTarget::All | SelfDevBuildTarget::Auto => vec![("jcode", "jcode")],
    };
    let wrapper = repo_dir.join("scripts").join("dev_cargo.sh");
    // `bash` on Windows may resolve to WSL, which cannot use the native Rust
    // toolchain or produce the Windows executable we publish. Avoid both that
    // ambiguity and native-vs-POSIX path translation by invoking Cargo directly.
    if wrapper.is_file() && !is_windows {
        let script = wrapper.to_string_lossy();
        let command = specs
            .iter()
            .map(|(package, binary)| {
                format!(
                    "{} build --profile {} -p {} --bin {}{}",
                    shell_escape(&script),
                    SELFDEV_CARGO_PROFILE,
                    package,
                    binary,
                    ""
                )
            })
            .collect::<Vec<_>>()
            .join(" && ");
        return SelfDevBuildCommand {
            program: "bash".to_string(),
            args: vec!["-lc".to_string(), command],
            display: display_build_command("scripts/dev_cargo.sh", &specs),
        };
    }

    let command = display_build_command("cargo", &specs);
    if is_windows {
        return SelfDevBuildCommand {
            program: "cargo".to_string(),
            args: cargo_build_args(&specs),
            display: command,
        };
    }

    SelfDevBuildCommand {
        program: "bash".to_string(),
        args: vec!["-lc".to_string(), command.clone()],
        display: command,
    }
}

fn cargo_build_args(specs: &[(&str, &str)]) -> Vec<String> {
    let mut args = vec![
        "build".to_string(),
        "--profile".to_string(),
        SELFDEV_CARGO_PROFILE.to_string(),
    ];
    for (package, binary) in specs {
        args.extend([
            "-p".to_string(),
            (*package).to_string(),
            "--bin".to_string(),
            (*binary).to_string(),
        ]);
    }
    args
}

fn display_build_command(program: &str, specs: &[(&str, &str)]) -> String {
    specs
        .iter()
        .map(|(package, binary)| {
            format!(
                "{} build --profile {} -p {} --bin {}{}",
                program, SELFDEV_CARGO_PROFILE, package, binary, ""
            )
        })
        .collect::<Vec<_>>()
        .join(" && ")
}

fn infer_selfdev_build_target(repo_dir: &Path) -> SelfDevBuildTarget {
    let output = jcode_env::command("git")
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .current_dir(repo_dir)
        .output();
    let Ok(output) = output else {
        return SelfDevBuildTarget::Tui;
    };
    if !output.status.success() {
        return SelfDevBuildTarget::Tui;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let paths: Vec<String> = text.lines().map(porcelain_path).collect();
    build_target_for_paths(paths.iter().map(String::as_str))
}

/// The path a `git status --porcelain=v1` line refers to, following renames.
fn porcelain_path(line: &str) -> String {
    let raw = line.get(3..).unwrap_or(line).trim();
    raw.rsplit_once(" -> ")
        .map(|(_, new_path)| new_path)
        .unwrap_or(raw)
        .to_string()
}

/// Which binaries the given changed paths require rebuilding. Pure, so the
/// routing is testable: getting this wrong means `selfdev build` silently
/// builds the wrong binary and a reload appears to do nothing.
fn build_target_for_paths<'a>(paths: impl Iterator<Item = &'a str>) -> SelfDevBuildTarget {
    for path in paths {
        let path = path.trim();
        if path.is_empty() {
            continue;
        }
        return SelfDevBuildTarget::Tui;
    }
    SelfDevBuildTarget::Tui
}

fn shell_escape(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn current_binary_built_at() -> Option<DateTime<Utc>> {
    let modified: SystemTime = std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok())?;
    Some(DateTime::<Utc>::from(modified))
}

pub fn current_binary_build_time_string() -> Option<String> {
    current_binary_built_at().map(|dt| dt.format("%Y-%m-%d %H:%M:%S %z").to_string())
}

/// Find the best development binary in the repo.
/// Prefers the newest local self-dev or release binary.
pub fn find_dev_binary(repo_dir: &Path) -> Option<PathBuf> {
    newest_existing_binary(vec![
        (selfdev_binary_path(repo_dir), "repo-selfdev"),
        (release_binary_path(repo_dir), "repo-release"),
    ])
    .map(|(path, _)| path)
}

/// Check if a directory is the jcode repository
pub fn is_jcode_repo(dir: &Path) -> bool {
    // Check for Cargo.toml with name = "jcode"
    let cargo_toml = dir.join("Cargo.toml");
    if !cargo_toml.exists() {
        return false;
    }

    // Check for a .git directory or gitdir file (worktrees use a file).
    if !dir.join(".git").exists() {
        return false;
    }

    // Read Cargo.toml and check package name
    if let Ok(content) = std::fs::read_to_string(&cargo_toml)
        && content.contains("name = \"jcode\"")
    {
        return true;
    }

    false
}

#[cfg(test)]
mod tests;
