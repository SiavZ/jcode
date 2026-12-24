// Purpose: Load ancestor and global instructions, overlays and tool preferences and account for prompt section sizes.
// Invariants: Read nearest ancestors first and deduplicate by canonical path while retaining distinct files with identical content.
// Outbound module/file tree:
// crates/jcode-base/src/prompt/guidance.rs
// └── crates/jcode-base/src/storage.rs
// Inbound consuming file tree:
// crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/prompt_tests/agents.rs
// ├── crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context_cache_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_tests/info_dock.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer/status_line.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
use std::path::Path;

/// Information about what's loaded in the context window
#[derive(Debug, Clone, Default)]
pub struct ContextInfo {
    // === Static (System Prompt) ===
    /// Base system prompt size (chars)
    pub system_prompt_chars: usize,
    /// Immutable session context size (chars), when persisted in transcript history.
    pub session_context_chars: usize,
    /// Whether project AGENTS.md was loaded
    pub has_project_agents_md: bool,
    /// Project AGENTS.md size (chars)
    pub project_agents_md_chars: usize,
    /// Whether global ~/AGENTS.md was loaded
    pub has_global_agents_md: bool,
    /// Global AGENTS.md size (chars)
    pub global_agents_md_chars: usize,
    /// Skills section size (chars)
    pub skills_chars: usize,
    /// Self-dev section size (chars)
    pub selfdev_chars: usize,
    /// Memory section size (chars)
    pub memory_chars: usize,
    /// Prompt overlay section size (chars)
    pub prompt_overlay_chars: usize,
    /// Preferred tools section size (chars)
    pub preferred_tools_chars: usize,
    // === Dynamic (Conversation) ===
    /// Tool definitions sent to API (chars)
    pub tool_defs_chars: usize,
    /// Number of tool definitions
    pub tool_defs_count: usize,
    /// User messages total size (chars)
    pub user_messages_chars: usize,
    /// Number of user messages
    pub user_messages_count: usize,
    /// Assistant messages total size (chars)
    pub assistant_messages_chars: usize,
    /// Number of assistant messages
    pub assistant_messages_count: usize,
    /// Tool calls size (chars)
    pub tool_calls_chars: usize,
    /// Number of tool calls
    pub tool_calls_count: usize,
    /// Tool results size (chars)
    pub tool_results_chars: usize,
    /// Number of tool results
    pub tool_results_count: usize,

    /// Total system prompt size (chars)
    pub total_chars: usize,
}

impl ContextInfo {
    /// Rough estimate of tokens (chars / 4 is a common approximation)
    pub fn estimated_tokens(&self) -> usize {
        self.total_chars / 4
    }

    pub fn prompt_prefix_chars(&self) -> usize {
        self.system_prompt_chars
            + self.session_context_chars
            + self.project_agents_md_chars
            + self.global_agents_md_chars
            + self.skills_chars
            + self.selfdev_chars
            + self.memory_chars
            + self.prompt_overlay_chars
            + self.preferred_tools_chars
            + self.tool_defs_chars
    }

    pub fn prompt_prefix_tokens(&self) -> usize {
        self.prompt_prefix_chars() / 4
    }

    pub fn tool_definition_tokens(&self) -> usize {
        self.tool_defs_chars / 4
    }

    /// Get breakdown as (label, chars, icon) tuples for display
    pub fn breakdown(&self) -> Vec<(&'static str, usize, &'static str)> {
        let mut parts = vec![
            ("sys", self.system_prompt_chars, "⚙"),
            ("session", self.session_context_chars, "🌍"),
        ];
        if self.has_project_agents_md {
            parts.push(("agents", self.project_agents_md_chars, "📋"));
        }
        if self.has_global_agents_md {
            parts.push(("~agents", self.global_agents_md_chars, "📋"));
        }
        if self.skills_chars > 0 {
            parts.push(("skills", self.skills_chars, "🔧"));
        }
        if self.selfdev_chars > 0 {
            parts.push(("dev", self.selfdev_chars, "🛠"));
        }
        if self.memory_chars > 0 {
            parts.push(("mem", self.memory_chars, "🧠"));
        }
        if self.prompt_overlay_chars > 0 {
            parts.push(("overlay", self.prompt_overlay_chars, "🧩"));
        }
        if self.preferred_tools_chars > 0 {
            parts.push(("tools", self.preferred_tools_chars, "🧰"));
        }
        parts
    }
}

fn same_canonical_path(first: &Path, second: &Path) -> bool {
    match (std::fs::canonicalize(first), std::fs::canonicalize(second)) {
        (Ok(first), Ok(second)) => first == second,
        _ => false,
    }
}

// Optional guidance contributes its original byte count even when the displayed text is trimmed.
fn load_file(path: &Path, label: &str) -> Option<(String, usize)> {
    if path.exists()
        && let Ok(content) = std::fs::read_to_string(path)
    {
        Some((format!("# {}\n\n{}", label, content.trim()), content.len()))
    } else {
        None
    }
}

pub(super) fn load_agents_md_files_from_dirs(
    project_dir: &Path,
    global_agents_md: Option<&Path>,
) -> (Option<String>, ContextInfo) {
    let mut contents = vec![];
    let mut info = ContextInfo::default();
    let mut seen = std::collections::HashSet::new();

    // Load the nearest instructions first, then walk outward. This makes
    // working-directory guidance the most local while preserving all parents.
    for (index, directory) in project_dir.ancestors().enumerate() {
        let path = directory.join("AGENTS.md");
        if let Ok(canonical) = std::fs::canonicalize(&path)
            && !seen.insert(canonical)
        {
            continue;
        }
        if let Some((content, size)) = load_file(
            &path,
            if index == 0 {
                "Project Instructions (AGENTS.md)"
            } else {
                "Ancestor Instructions (AGENTS.md)"
            },
        ) {
            if index == 0 {
                info.has_project_agents_md = true;
                info.project_agents_md_chars = size;
            }
            contents.push(content);
        }
    }

    // Canonical file identity handles cwd=$HOME as well as symlinked aliases.
    // If either file is absent or cannot be resolved, loading below remains the
    // source of truth and simply skips unreadable files.
    if let Some(global_agents_md) = global_agents_md
        && std::fs::canonicalize(global_agents_md)
            .map(|canonical| seen.insert(canonical))
            .unwrap_or(true)
        && let Some((content, size)) =
            load_file(global_agents_md, "Global Instructions (~/AGENTS.md)")
    {
        info.has_global_agents_md = true;
        info.global_agents_md_chars = size;
        contents.push(content);
    }

    if contents.is_empty() {
        (None, info)
    } else {
        (Some(contents.join("\n\n")), info)
    }
}

/// Load AGENTS.md files from a specific working directory.
pub fn load_agents_md_files_from_dir(working_dir: Option<&Path>) -> (Option<String>, ContextInfo) {
    let project_dir = working_dir.unwrap_or(Path::new("."));
    match crate::storage::user_home_path("AGENTS.md") {
        Ok(global) => load_agents_md_files_from_dirs(project_dir, Some(&global)),
        Err(_) => load_agents_md_files_from_dirs(project_dir, None),
    }
}

/// Load optional prompt overlay markdown from ~/.jcode/ and ./.jcode/
pub(super) fn load_prompt_overlay_files_from_dir(
    working_dir: Option<&Path>,
) -> (Option<String>, usize) {
    let mut contents = vec![];
    let mut total_chars = 0usize;

    let project_dir = working_dir.unwrap_or(Path::new("."));
    let project_overlay = project_dir.join(".jcode").join("prompt-overlay.md");
    if let Some((content, size)) = load_file(
        &project_overlay,
        "Project Prompt Overlay (.jcode/prompt-overlay.md)",
    ) {
        total_chars += size;
        contents.push(content);
    }

    if let Ok(global_overlay) = crate::storage::jcode_dir().map(|dir| dir.join("prompt-overlay.md"))
        && !same_canonical_path(&project_overlay, &global_overlay)
        && let Some((content, size)) = load_file(
            &global_overlay,
            "Global Prompt Overlay (~/.jcode/prompt-overlay.md)",
        )
    {
        total_chars += size;
        contents.push(content);
    }

    if contents.is_empty() {
        (None, 0)
    } else {
        (Some(contents.join("\n\n")), total_chars)
    }
}

/// Load optional preferred-tool guidance from ~/.jcode/ and ./.jcode/
pub(super) fn load_preferred_tools_files_from_dir(
    working_dir: Option<&Path>,
) -> (Option<String>, usize) {
    let mut contents = vec![];
    let mut total_chars = 0usize;

    let project_dir = working_dir.unwrap_or(Path::new("."));
    let project_preferred_tools = project_dir.join(".jcode").join("preferred-tools.md");
    if let Some((content, size)) = load_file(
        &project_preferred_tools,
        "Project Preferred Tools (.jcode/preferred-tools.md)",
    ) {
        total_chars += size;
        contents.push(content);
    }

    if let Ok(global_preferred_tools) =
        crate::storage::jcode_dir().map(|dir| dir.join("preferred-tools.md"))
        && !same_canonical_path(&project_preferred_tools, &global_preferred_tools)
        && let Some((content, size)) = load_file(
            &global_preferred_tools,
            "Global Preferred Tools (~/.jcode/preferred-tools.md)",
        )
    {
        total_chars += size;
        contents.push(content);
    }

    if contents.is_empty() {
        (None, 0)
    } else {
        (Some(contents.join("\n\n")), total_chars)
    }
}
