// Purpose: Extract edit destinations from tool arguments and resolve them against the session working directory.
// Invariants: Ignore non-edit tools and deleted unified diff destinations. Normalize components lexically and require a repository root for attribution.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// └── crates/jcode-tui/src/tui/info_widget_git_tests.rs
/// Paths an edit-style tool call wrote to, as given in its input (absolute or
/// relative to the session working directory). Non-edit tools yield nothing.
pub(crate) fn edited_paths_from_tool_call(name: &str, input: &serde_json::Value) -> Vec<String> {
    if !crate::tui::ui::tools_ui::is_edit_tool_name(name) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for key in ["file_path", "path"] {
        if let Some(p) = input.get(key).and_then(|v| v.as_str()) {
            out.push(p.to_string());
        }
    }
    if let Some(text) = input
        .get("patch_text")
        .or_else(|| input.get("patch"))
        .and_then(|v| v.as_str())
    {
        for line in text.lines() {
            let t = line.trim();
            let codex = t
                .strip_prefix("*** Update File: ")
                .or_else(|| t.strip_prefix("*** Add File: "))
                .or_else(|| t.strip_prefix("*** Move to: "));
            let unified = line
                .strip_prefix("+++ ")
                .map(|r| r.split('\t').next().unwrap_or(r))
                .filter(|r| *r != "/dev/null")
                .map(|r| r.strip_prefix("b/").unwrap_or(r));
            if let Some(p) = codex.or(unified) {
                out.push(p.trim().to_string());
            }
        }
    }
    out
}

/// Resolve an edited path to an absolute, lexically normalized path.
/// Relative paths are taken relative to the session working directory.
pub(crate) fn resolve_edited_path(path: &str, working_dir: Option<&str>) -> std::path::PathBuf {
    let p = std::path::Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(wd) = working_dir {
        std::path::Path::new(wd).join(p)
    } else {
        p.to_path_buf()
    };
    let mut out = std::path::PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether a repo-relative dirty path is one the agent edited this session.
pub(crate) fn is_agent_edited(
    repo_root: Option<&std::path::Path>,
    repo_path: &str,
    edited: &std::collections::HashSet<std::path::PathBuf>,
) -> bool {
    let Some(root) = repo_root else {
        return false;
    };
    let rel = repo_path
        .rsplit(" -> ")
        .next()
        .unwrap_or(repo_path)
        .trim_matches('"');
    edited.contains(&root.join(rel.trim_end_matches('/')))
}
