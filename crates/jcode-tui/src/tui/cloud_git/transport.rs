// Purpose: Build local and SSH commands for workspace scripts and Git snapshots.
// Invariants: Quote the working directory separately and limit connection reuse to the managed configuration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: git [runtime]
// ├── external: sh [runtime]
// ├── external: ssh [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_git/tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/cloud_status/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// Fixed script and NUL-framed status avoid shell interpolation and ambiguous
// filenames. A failed status query must never turn into a clean snapshot.
const SCRIPT: &str = r#"
export GIT_OPTIONAL_LOCKS=0 LC_ALL=C
command -v git >/dev/null 2>&1 || exit 43
[ -d "$1" ] || exit 43
cd -- "$1" || exit 43
root=$(git rev-parse --show-toplevel 2>&1) || {
    case "$root" in *'not a git repository'*) exit 42 ;; *) exit 43 ;; esac
}
branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null || git rev-parse --short HEAD 2>/dev/null) || exit 43
counts=$(git rev-list --left-right --count 'HEAD...@{upstream}' 2>/dev/null) || counts='0 0'
printf 'jcode-git-v1\000%s\000%s\000%s\000' "$root" "$branch" "$counts"
git status --porcelain=v1 -z --untracked-files=all || exit 43
printf '\000'
git diff --numstat HEAD 2>/dev/null || :
"#;

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(super) fn command(
    host: Option<&str>,
    config: Option<&std::path::Path>,
    dir: &str,
) -> tokio::process::Command {
    script_command(host, config, dir, SCRIPT)
}

pub(crate) fn script_command(
    host: Option<&str>,
    config: Option<&std::path::Path>,
    dir: &str,
    script: &str,
) -> tokio::process::Command {
    script_command_inner(host, config, dir, script, false)
}

/// Large JSON transcripts benefit from SSH's negotiated stream compression.
/// Small workspace probes keep their existing uncompressed transport.
pub(crate) fn compressed_script_command(
    host: Option<&str>,
    config: Option<&std::path::Path>,
    dir: &str,
    script: &str,
) -> tokio::process::Command {
    script_command_inner(host, config, dir, script, true)
}

fn script_command_inner(
    host: Option<&str>,
    config: Option<&std::path::Path>,
    dir: &str,
    script: &str,
    compressed: bool,
) -> tokio::process::Command {
    let mut cmd = if let Some(host) = host {
        let mut cmd = jcode_env::tokio_command("ssh");
        let managed_config = host == "jcode-cloud"
            && config.is_some_and(|path| {
                crate::storage::jcode_dir().is_ok_and(|home| path == home.join("cloud/ssh_config"))
            });
        if compressed {
            cmd.arg("-C");
        }
        if let Some(config) = config {
            cmd.arg("-F").arg(config);
        }
        cmd.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ForwardX11=no",
            "-o",
            "Tunnel=no",
            "-o",
            "AddKeysToAgent=no",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "RemoteCommand=none",
            "-o",
            "SessionType=default",
            "-o",
            "ControlMaster=no",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=1",
        ]);
        // Borrow the account-scoped managed master without owning or stopping
        // it. Custom SSH configurations remain isolated from arbitrary muxes.
        if !managed_config {
            cmd.args(["-S", "none"]);
        }
        cmd.arg("--")
            .arg(host)
            .arg(format!("sh -c {} sh {}", quote(script), quote(dir)));
        cmd
    } else {
        let mut cmd = jcode_env::tokio_command("sh");
        cmd.args(["-c", script, "sh", dir]);
        cmd
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    cmd
}
