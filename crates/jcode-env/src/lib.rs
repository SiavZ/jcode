// Purpose: Overlay environment changes for Jcode lookups, platform directories and child processes.
// Invariants: Writes leave the process environment intact. Removed keys mask inherited values and Windows keys compare case-insensitively.
// Outbound module/file tree:
// crates/jcode-env/src/lib.rs
// ├── external: dirs [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/byok/completion.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/bedrock_placeholder_default_tests.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope_tests.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/pricing/tests.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-base/src/provider/tests/claude_code.rs
// ├── crates/jcode-base/src/provider/tests/context_budget.rs
// ├── crates/jcode-base/src/provider/tests/issue_534_profile_preservation.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution_additional_tests.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_tests.rs
// ├── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/auth/login.rs
// ├── crates/jcode-sdk/src/auth/tests.rs
// ├── crates/jcode-sdk/src/auth/tests/processes.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/launch/tests.rs
// ├── crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-sdk/src/launch_tests.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh/options.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// ├── crates/jcode-sdk/src/ssh_integration_tests.rs
// ├── crates/jcode-sdk/src/worktrees.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-serverless-tui/src/sources.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// ├── crates/jcode-terminal-prompt/src/qr.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_496_input_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/keybinding_hot_reload.rs
// ├── crates/jcode-tui/src/tui/app/tests/latex_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_recent_project_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/provider_env.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_live_worker_lane_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/thinking.rs
// ├── src/cli/cloud_move/handoff.rs
// ├── src/cli/commands/tests/session_routing.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// └── src/cli/dispatch/server_lifecycle/spawn.rs
#![deny(unsafe_code)]
//! In-process environment overlay.
//!
//! Rust 2024 marks `std::env::set_var`/`remove_var` unsafe because mutating
//! the process environment can race with concurrent reads (including from
//! foreign code such as libc `getenv`). jcode never mutates the real process
//! environment. Instead, [`set_var`] and [`remove_var`] record values in a
//! global overlay. [`var`], [`var_os`], and [`vars`] read the overlay first and
//! fall back to the real environment. Child processes created through
//! [`command`] / [`tokio_command`] (or passed to [`apply`]) inherit the overlay
//! so subprocess behavior matches the old mutate-the-real-env semantics.

#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::env::VarError;
use std::ffi::{OsStr, OsString};
use std::sync::{OnceLock, RwLock};

/// `Some(value)` = set, `None` = removed.
type Overlay = BTreeMap<OsString, (OsString, Option<OsString>)>;

fn overlay() -> &'static RwLock<Overlay> {
    static OVERLAY: OnceLock<RwLock<Overlay>> = OnceLock::new();
    OVERLAY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn read() -> std::sync::RwLockReadGuard<'static, Overlay> {
    overlay().read().unwrap_or_else(|e| e.into_inner())
}

fn write() -> std::sync::RwLockWriteGuard<'static, Overlay> {
    overlay().write().unwrap_or_else(|e| e.into_inner())
}

/// Lookup key. Windows env names are case-insensitive.
fn norm(key: &OsStr) -> OsString {
    if cfg!(windows) {
        key.to_string_lossy().to_uppercase().into()
    } else {
        key.to_os_string()
    }
}

/// Set a variable in the jcode environment overlay. Does not touch the real
/// process environment.
pub fn set_var<K: AsRef<OsStr>, V: AsRef<OsStr>>(key: K, value: V) {
    let key = key.as_ref();
    write().insert(
        norm(key),
        (key.to_os_string(), Some(value.as_ref().to_os_string())),
    );
}

/// Remove a variable from the jcode environment view (masks the real env).
pub fn remove_var<K: AsRef<OsStr>>(key: K) {
    let key = key.as_ref();
    write().insert(norm(key), (key.to_os_string(), None));
}

/// Overlay-aware `std::env::var_os`.
pub fn var_os<K: AsRef<OsStr>>(key: K) -> Option<OsString> {
    let key = key.as_ref();
    if let Some((_, value)) = read().get(&norm(key)) {
        return value.clone();
    }
    std::env::var_os(key)
}

/// Overlay-aware `std::env::var`.
pub fn var<K: AsRef<OsStr>>(key: K) -> Result<String, VarError> {
    match var_os(key) {
        Some(value) => value.into_string().map_err(VarError::NotUnicode),
        None => Err(VarError::NotPresent),
    }
}

/// Overlay-aware `std::env::vars_os`.
pub fn vars_os() -> std::vec::IntoIter<(OsString, OsString)> {
    let overlay = read();
    let mut out: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !overlay.contains_key(&norm(k)))
        .collect();
    out.extend(
        overlay
            .values()
            .filter_map(|(k, v)| v.as_ref().map(|v| (k.clone(), v.clone()))),
    );
    out.into_iter()
}

/// Overlay-visible Unicode environment. Use [`vars_os`] to include non-Unicode entries.
pub fn vars() -> std::vec::IntoIter<(String, String)> {
    vars_os()
        .filter_map(|(k, v)| match (k.into_string(), v.into_string()) {
            (Ok(k), Ok(v)) => Some((k, v)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Snapshot of overlay entries: `(key, Some(value))` for set, `None` for removed.
pub fn overlay_entries() -> Vec<(OsString, Option<OsString>)> {
    read().values().cloned().collect()
}

/// Apply the overlay to a std command so the child sees jcode's env view.
pub fn apply(cmd: &mut std::process::Command) -> &mut std::process::Command {
    for (key, value) in overlay_entries() {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

/// `std::process::Command::new` with the overlay applied.
pub fn command<S: AsRef<OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    apply(&mut cmd);
    cmd
}

/// Apply the overlay to a tokio command.
#[cfg(feature = "tokio")]
pub fn apply_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for (key, value) in overlay_entries() {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

/// `tokio::process::Command::new` with the overlay applied.
#[cfg(feature = "tokio")]
pub fn tokio_command<S: AsRef<OsStr>>(program: S) -> tokio::process::Command {
    tokio::process::Command::from(command(program))
}

/// Restores a variable's previous overlay-visible value on drop.
#[must_use]
pub struct EnvVarGuard {
    key: OsString,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    pub fn set<K: AsRef<OsStr>, V: AsRef<OsStr>>(key: K, value: V) -> Self {
        let guard = Self::capture(key);
        set_var(&guard.key, value);
        guard
    }

    pub fn remove<K: AsRef<OsStr>>(key: K) -> Self {
        let guard = Self::capture(key);
        remove_var(&guard.key);
        guard
    }

    pub fn capture<K: AsRef<OsStr>>(key: K) -> Self {
        let key = key.as_ref().to_os_string();
        let previous = var_os(&key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => set_var(&self.key, value),
            None => remove_var(&self.key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn unicode_iteration_skips_unrepresentable_values() {
        use std::os::unix::ffi::OsStrExt;
        let key = "JCODE_ENV_TEST_NON_UNICODE";
        let raw = OsStr::from_bytes(b"\xff");
        let _guard = EnvVarGuard::set(key, raw);
        assert!(vars_os().any(|(k, v)| k == key && v == raw));
        assert!(!vars().any(|(k, _)| k == key));
    }

    #[test]
    fn overlay_set_remove_and_children() {
        let key = "JCODE_ENV_OVERLAY_TEST_KEY";
        assert!(var(key).is_err());
        {
            let _g = EnvVarGuard::set(key, "v1");
            assert_eq!(var(key).unwrap(), "v1");
            assert!(std::env::var_os(key).is_none(), "real env untouched");
            assert!(vars().any(|(k, v)| k == key && v == "v1"));
            #[cfg(unix)]
            {
                let out = command("sh")
                    .args(["-c", "printf %s \"$JCODE_ENV_OVERLAY_TEST_KEY\""])
                    .output()
                    .unwrap();
                assert_eq!(out.stdout, b"v1");
            }
        }
        assert!(var(key).is_err());
        // removal masks real env
        let _g = EnvVarGuard::remove("PATH");
        assert!(var_os("PATH").is_none());
        assert!(!vars_os().any(|(k, _)| k == "PATH"));
    }
}

fn overlay_path(key: &str) -> Option<Option<std::path::PathBuf>> {
    read()
        .get(&norm(OsStr::new(key)))
        .map(|(_, v)| v.clone().filter(|v| !v.is_empty()).map(Into::into))
}

/// Overlay-aware `dirs::home_dir`.
pub fn home_dir() -> Option<std::path::PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match overlay_path(key) {
        Some(path) => path,
        None => dirs::home_dir(),
    }
}

/// Resolve an overlay-aware platform dir. `xdg` is the Linux override key,
/// `win` the Windows key, `linux`/`mac` are paths relative to home.
fn platform_dir(
    xdg: &str,
    win: &str,
    linux: &str,
    mac: &str,
    fallback: fn() -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        return match overlay_path(win) {
            Some(path) => path,
            None => fallback(),
        };
    }
    if cfg!(target_os = "linux")
        && let Some(path) = overlay_path(xdg).flatten().filter(|p| p.is_absolute())
    {
        return Some(path);
    }
    if cfg!(target_os = "linux") && overlay_path(xdg).is_some() || overlay_path("HOME").is_some() {
        let rel = if cfg!(target_os = "macos") {
            mac
        } else {
            linux
        };
        return home_dir().map(|home| home.join(rel));
    }
    fallback()
}

/// Overlay-aware `dirs::config_dir`.
pub fn config_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_CONFIG_HOME",
        "APPDATA",
        ".config",
        "Library/Application Support",
        dirs::config_dir,
    )
}

/// Overlay-aware `dirs::cache_dir`.
pub fn cache_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_CACHE_HOME",
        "LOCALAPPDATA",
        ".cache",
        "Library/Caches",
        dirs::cache_dir,
    )
}

/// Overlay-aware `dirs::data_dir`.
pub fn data_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_DATA_HOME",
        "APPDATA",
        ".local/share",
        "Library/Application Support",
        dirs::data_dir,
    )
}
