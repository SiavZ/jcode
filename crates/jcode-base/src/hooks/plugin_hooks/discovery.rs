//! Purpose: Parse plugin hook manifests and command registrations under a canonical plugin root.
//! Invariants: Discovery reads each canonical document once and never executes commands or creates plugin data.
//! Outbound module/file tree:
//! crates/jcode-base/src/hooks/plugin_hooks/discovery.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks.rs
//! ├── external: anyhow [runtime]
//! ├── external: regex [runtime]
//! ├── external: serde_json [runtime]
//! └── external: std [runtime]
use super::CommandHook;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn read_json(
    root: &Path,
    path: &Path,
    seen: &mut std::collections::HashSet<PathBuf>,
    diagnostics: &mut Vec<String>,
) -> Option<Value> {
    let canonical = match path.canonicalize() {
        Ok(path) if path.starts_with(root) => path,
        Ok(_) => {
            diagnostics.push(format!("hook file escapes plugin root: {}", path.display()));
            return None;
        }
        Err(error) => {
            diagnostics.push(format!("{}: {error}", path.display()));
            return None;
        }
    };
    if !seen.insert(canonical.clone()) {
        if !root
            .join("hooks/hooks.json")
            .canonicalize()
            .is_ok_and(|default| default == canonical)
        {
            diagnostics.push(format!("duplicate plugin hook file: {}", path.display()));
        }
        return None;
    }
    match std::fs::read(&canonical)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
    {
        Ok(value) => Some(value),
        Err(error) => {
            diagnostics.push(format!("{}: {error}", path.display()));
            None
        }
    }
}

pub(super) fn load_root(root: &Path) -> (Vec<CommandHook>, Vec<String>) {
    let mut diagnostics = Vec::new();
    let root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) => return (Vec::new(), vec![format!("invalid plugin root: {error}")]),
    };
    let mut seen = std::collections::HashSet::new();
    let manifest_path = root.join(".claude-plugin/plugin.json");
    let manifest = if manifest_path.is_file() {
        read_json(&root, &manifest_path, &mut seen, &mut diagnostics)
    } else {
        None
    };
    let mut documents = Vec::new();
    let default = root.join("hooks/hooks.json");
    if default.is_file()
        && let Some(value) = read_json(&root, &default, &mut seen, &mut diagnostics)
    {
        documents.push(value);
    }
    if let Some(hooks) = manifest.as_ref().and_then(|m| m.get("hooks")) {
        let entries = hooks
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![hooks.clone()]);
        for entry in entries {
            if let Some(path) = entry.as_str() {
                let path = path
                    .replace("${CLAUDE_PLUGIN_ROOT}", &root.to_string_lossy())
                    .replace("$CLAUDE_PLUGIN_ROOT", &root.to_string_lossy());
                let path = root.join(path);
                if path == default {
                    continue;
                }
                if let Some(value) = read_json(&root, &path, &mut seen, &mut diagnostics) {
                    documents.push(value);
                }
            } else if entry.is_object() {
                documents.push(entry);
            } else {
                diagnostics
                    .push("unsupported manifest hooks entry (expected path or object)".into());
            }
        }
    }
    let mut commands = Vec::new();
    for document in documents {
        let Some(events) = document.get("hooks").unwrap_or(&document).as_object() else {
            diagnostics.push("hooks must be an event object".into());
            continue;
        };
        for (event, groups) in events {
            if !matches!(
                event.as_str(),
                "SessionStart" | "SessionEnd" | "PreToolUse" | "PostToolUse"
            ) {
                diagnostics.push(format!("unsupported plugin hook event {event}"));
                continue;
            }
            let Some(groups) = groups.as_array() else {
                diagnostics.push(format!("{event}: groups must be an array"));
                continue;
            };
            for group in groups {
                let matcher = match group.get("matcher") {
                    None => None,
                    Some(Value::String(s)) if s.is_empty() || s == "*" => None,
                    Some(Value::String(s))
                        if matches!(event.as_str(), "PreToolUse" | "PostToolUse") =>
                    {
                        match regex::Regex::new(s) {
                            Ok(r) => Some(r),
                            Err(e) => {
                                diagnostics.push(format!("invalid {event} matcher: {e}"));
                                continue;
                            }
                        }
                    }
                    _ => {
                        diagnostics.push(format!("unsupported {event} matcher"));
                        continue;
                    }
                };
                let Some(hooks) = group.get("hooks").and_then(Value::as_array) else {
                    diagnostics.push(format!("{event}: missing hooks array"));
                    continue;
                };
                for hook in hooks {
                    if hook.get("type").and_then(Value::as_str) != Some("command")
                        || hook.get("async").and_then(Value::as_bool) == Some(true)
                    {
                        diagnostics.push(format!(
                            "{event}: only synchronous command hooks are supported"
                        ));
                        continue;
                    }
                    let Some(command) = hook
                        .get("command")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    else {
                        diagnostics.push(format!("{event}: missing command"));
                        continue;
                    };
                    let args = match hook.get("args") {
                        None => None,
                        Some(value) => match serde_json::from_value::<Vec<String>>(value.clone()) {
                            Ok(args) => Some(args),
                            Err(error) => {
                                diagnostics
                                    .push(format!("{event}: args must be a string array: {error}"));
                                continue;
                            }
                        },
                    };
                    let timeout = match hook.get("timeout") {
                        // Until Claude's version-specific default is known, use
                        // jcode's existing bounded hook policy, not a guessed value.
                        None => {
                            crate::config::config().hooks.pre_tool_timeout_ms.max(1) as f64 / 1000.0
                        }
                        Some(v) => match v
                            .as_f64()
                            .filter(|n| n.is_finite() && *n > 0.0 && *n <= 3600.0)
                        {
                            Some(n) => n,
                            None => {
                                diagnostics.push(format!("{event}: invalid timeout"));
                                continue;
                            }
                        },
                    };
                    commands.push(CommandHook {
                        event: event.clone(),
                        command: command.into(),
                        args,
                        root: root.clone(),
                        plugin: None,
                        matcher: matcher.clone(),
                        timeout: Duration::from_secs_f64(timeout),
                    });
                }
            }
        }
    }
    (commands, diagnostics)
}
