// Purpose: Collect tool versions, MCP server names and the host label of this machine.
// Invariants: MCP servers are listed by name only.
// Outbound module/file tree:
// src/cli/cloud_move/machine_facts.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use std::path::Path;

use crate::storage;

pub(super) fn toolchain_hints(root: Option<&Path>) -> Vec<String> {
    let Some(root) = root else { return Vec::new() };
    [
        ("rust-toolchain.toml", "rust (rust-toolchain.toml)"),
        ("rust-toolchain", "rust (rust-toolchain)"),
        ("Cargo.toml", "cargo"),
        (".nvmrc", "node (.nvmrc)"),
        ("package.json", "node/npm"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("pyproject.toml", "python (pyproject)"),
        ("requirements.txt", "python (requirements.txt)"),
        ("go.mod", "go"),
        (".tool-versions", "asdf (.tool-versions)"),
        ("flake.nix", "nix flake"),
        (".devcontainer/devcontainer.json", "devcontainer"),
        ("Dockerfile", "docker"),
    ]
    .iter()
    .filter(|(file, _)| root.join(file).exists())
    .map(|(_, label)| label.to_string())
    .collect()
}

pub(super) fn configured_mcp_servers() -> Vec<String> {
    let Ok(dir) = storage::jcode_dir() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read(dir.join("mcp.json")) else {
        return Vec::new();
    };
    serde_json::from_slice::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| {
            v.get("servers")
                .and_then(|s| s.as_object())
                .map(|m| m.keys().cloned().collect())
        })
        .unwrap_or_default()
}

pub(super) fn local_host_label() -> String {
    jcode_env::var("JCODE_CLOUD_HOST_LABEL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "local".to_string())
}
