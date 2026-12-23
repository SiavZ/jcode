// Purpose: Read the working directory cloud environment and wrap repository Cargo invocations with the local logging helper.
// Invariants: Keep environment values out of errors, quote wrapper paths and kill armed Unix groups on drop.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── scripts/dev_cargo.sh
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// └── crates/jcode-app-core/src/tool/bash_tests.rs
use super::*;
/// Keep cloud environment values out of tool arguments and transcript output.
/// Read on each spawn so a just-completed opaque transfer is available to the
/// next command without changing the long-lived daemon's global environment.
pub(super) fn cloud_command_environment(
    working_dir: Option<&Path>,
) -> Result<std::collections::BTreeMap<String, String>> {
    let root = match working_dir {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir()?,
    };
    crate::cloud_environment::load_environment(&root)
        .map_err(|_| anyhow::anyhow!("could not load saved cloud environment"))
}

#[cfg(unix)]
pub(super) struct ProcessGroupKillGuard {
    pid: Option<u32>,
}

#[cfg(unix)]
impl ProcessGroupKillGuard {
    pub(super) fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    pub(super) fn disarm(&mut self) {
        self.pid = None;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroupKillGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.pid
            && let Err(error) = crate::platform::signal_detached_process_group(pid, libc::SIGKILL)
        {
            crate::logging::debug(&format!(
                "Cannot terminate dropped background process group: {error}"
            ));
        }
    }
}

#[cfg(unix)]
pub(super) fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

/// Route ordinary `cargo` invocations (including those inside child scripts)
/// through the repository wrapper. Besides applying the project's build policy,
/// that wrapper appends real action timings to rust-actions.jsonl.
#[cfg(unix)]
pub(super) fn wrap_repo_cargo_commands(
    command: &str,
    working_dir: Option<&Path>,
) -> Option<String> {
    let working_dir = working_dir?;
    let repo = crate::build::find_repo_in_ancestors(working_dir)?;
    let wrapper = repo.join("scripts").join("dev_cargo.sh");
    if !wrapper.is_file() {
        return None;
    }

    Some(format!(
        r#"export JCODE_DEV_CARGO_SCRIPT={wrapper}
cargo() {{
  if [[ "${{JCODE_IN_DEV_CARGO:-0}}" == "1" ]]; then
    command cargo "$@"
  else
    JCODE_IN_DEV_CARGO=1 "$JCODE_DEV_CARGO_SCRIPT" "$@"
  fi
}}
export -f cargo
{command}"#,
        wrapper = shell_single_quote(&wrapper.to_string_lossy()),
    ))
}
