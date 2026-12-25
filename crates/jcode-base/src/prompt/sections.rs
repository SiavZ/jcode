// Purpose: Select base and swarm templates and render skill listings and product-specific self-development guidance.
// Invariants: Prefer nonempty project overrides over global and embedded templates and clip descriptions on Unicode character boundaries.
// Outbound module/file tree:
// crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/prompt/desktop_selfdev_mode.txt
// ├── crates/jcode-base/src/prompt/mission_continuation.md
// ├── crates/jcode-base/src/prompt/selfdev_focus_tui.txt
// ├── crates/jcode-base/src/prompt/selfdev_maintainer_mode.txt
// ├── crates/jcode-base/src/prompt/selfdev_mode.txt
// ├── crates/jcode-base/src/prompt/swarm_prompt.md
// ├── crates/jcode-base/src/prompt/system_prompt.md
// ├── crates/jcode-base/src/storage.rs
// └── crates/jcode-selfdev-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/prompt/session.rs
// ├── crates/jcode-base/src/prompt_tests.rs
// ├── crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// └── crates/jcode-tui/src/tui/app/serverless_recovery.rs
use std::path::Path;

/// Default system prompt for jcode (embedded at compile time)
pub const DEFAULT_SYSTEM_PROMPT: &str = include_str!("system_prompt.md");

/// Load the base system prompt, allowing the user to fully replace the built-in
/// [`DEFAULT_SYSTEM_PROMPT`]. Precedence: project `./.jcode/system-prompt.md`,
/// then global `~/.jcode/system-prompt.md`, then the built-in default.
///
/// This is a *replacement* hook. To merely add guidance on top of the default,
/// use `.jcode/prompt-overlay.md` instead.
pub fn load_base_system_prompt(working_dir: Option<&Path>) -> String {
    load_template(working_dir, "system-prompt.md", DEFAULT_SYSTEM_PROMPT)
}

fn load_template(working_dir: Option<&Path>, name: &str, fallback: &str) -> String {
    let project = working_dir
        .unwrap_or(Path::new("."))
        .join(".jcode")
        .join(name);
    let global = match crate::storage::jcode_dir() {
        Ok(home) => Some(home.join(name)),
        Err(_) => None,
    };
    for path in [Some(project), global].into_iter().flatten() {
        if let Ok(content) = std::fs::read_to_string(path) {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    fallback.to_string()
}

/// Prompt guidance for the optional Mermaid rendering capability.
pub const MERMAID_PROMPT: &str = "# Mermaid\n\nRender fenced `mermaid` blocks inline.";

/// Harness capabilities that conditionally contribute prompt modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptCapabilities {
    pub mermaid: bool,
}

impl Default for PromptCapabilities {
    fn default() -> Self {
        Self { mermaid: true }
    }
}

impl PromptCapabilities {
    pub(super) fn current() -> Self {
        Self {
            mermaid: crate::config::config().features.mermaid,
        }
    }
}

pub(super) fn base_system_prompt_parts(
    capabilities: PromptCapabilities,
    working_dir: Option<&Path>,
) -> Vec<String> {
    let mut parts = vec![load_base_system_prompt(working_dir)];
    if capabilities.mermaid {
        parts.push(MERMAID_PROMPT.to_string());
    }
    parts
}

/// Built-in default swarm prompt: model-routing guidance for spawned swarm
/// agents (which model/effort to pick per task kind). Users can override it by
/// creating `~/.jcode/swarm-prompt.md` (global) or `./.jcode/swarm-prompt.md`
/// (project). See [`load_swarm_prompt`].
pub const DEFAULT_SWARM_PROMPT: &str = include_str!("swarm_prompt.md");

/// Load the swarm prompt used to steer swarm model routing. Precedence:
/// project `./.jcode/swarm-prompt.md`, then global `~/.jcode/swarm-prompt.md`,
/// then the built-in [`DEFAULT_SWARM_PROMPT`].
pub fn load_swarm_prompt(working_dir: Option<&Path>) -> String {
    load_template(working_dir, "swarm-prompt.md", DEFAULT_SWARM_PROMPT.trim())
}

/// Reasoning-effort sentinel that enables swarm mode. Providers translate this
/// to the configured root effort (low by default) when building API requests,
/// while the UI/session keep the literal `swarm` marker so the agent knows to
/// append [`SWARM_USER_MESSAGE_REMINDER`] to the user's message.
pub const SWARM_EFFORT: &str = "swarm";

/// Appended to each user message while swarm mode is active.
pub const SWARM_USER_MESSAGE_REMINDER: &str = "Use swarms to get things done in parallel. Delegate substantive work to workers. As coordinator, plan assignments, resolve blockers, review worker reports, and integrate the result. Use worker-owned todo lanes when available; ready lanes start automatically.";

/// Returns true when `effort` is the swarm sentinel, case-insensitive.
pub fn is_swarm_effort(effort: &str) -> bool {
    effort.trim().eq_ignore_ascii_case(SWARM_EFFORT)
}

/// Configured root reasoning level for the swarm sentinel. Providers translate
/// this real level to their supported range while retaining the sentinel in
/// session state. Ordinary reasoning efforts are left untouched.
pub fn swarm_root_reasoning_effort(effort: &str) -> Option<&'static str> {
    is_swarm_effort(effort).then(|| crate::config::config().agents.root_effort_for_swarm())
}

/// True when an effort rung is swarm mode rather than a plain reasoning level.
/// Swarm mode must not be treated as a per-model effort variant.
pub fn is_swarm_mode_effort(effort: &str) -> bool {
    is_swarm_effort(effort)
}

/// Append the swarm reminder to a user message when swarm mode is active.
/// No-op otherwise, and idempotent. A provider wake is no user message, and one
/// with text behind it would no longer be known as a wake.
pub fn with_swarm_user_message_reminder(message: &str, effort: Option<&str>) -> String {
    if !effort.is_some_and(is_swarm_effort)
        || message.contains(SWARM_USER_MESSAGE_REMINDER)
        || jcode_message_types::is_provider_wake(message)
    {
        return message.to_string();
    }
    if message.trim().is_empty() {
        return SWARM_USER_MESSAGE_REMINDER.to_string();
    }
    format!("{}\n\n{}", message.trim_end(), SWARM_USER_MESSAGE_REMINDER)
}

/// Mission-continuation template (embedded at compile time). Consumed by the
/// `mission` module in the upper `jcode-app-core` layer; the asset lives here
/// alongside the other prompt templates.
pub const MISSION_CONTINUATION_TEMPLATE: &str = include_str!("mission_continuation.md");
const SELFDEV_MODE_PROMPT: &str = include_str!("selfdev_mode.txt");
const SELFDEV_MAINTAINER_PROMPT: &str = include_str!("selfdev_maintainer_mode.txt");
pub(super) const DESKTOP_SELFDEV_MODE_PROMPT: &str = include_str!("desktop_selfdev_mode.txt");
const SELFDEV_FOCUS_TUI_PROMPT: &str = include_str!("selfdev_focus_tui.txt");

/// Skill info for system prompt
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
}

pub(super) const SKILL_DESC_MAX_CHARS: usize = 120;

pub(super) fn clip_skill_description(description: &str) -> String {
    let one_line = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= SKILL_DESC_MAX_CHARS {
        return one_line;
    }

    let mut clipped: String = one_line
        .chars()
        .take(SKILL_DESC_MAX_CHARS.saturating_sub(1))
        .collect();
    clipped.push('…');
    clipped
}

pub(super) fn build_available_skills_section(available_skills: &[SkillInfo]) -> Option<String> {
    if available_skills.is_empty() {
        return None;
    }

    let mut section = "# Available Skills\n\nSkills are packaged instructions for specific kinds of tasks. When a task matches one, load it first with the `skill_manage` tool (`name`, optional `args`; called `Skill` on some providers) and follow it. The user can also run one with `/skillname`:\n".to_string();
    for skill in available_skills {
        section.push_str(&format!("\n- `/{} `", skill.name));
        // Empty for skills set to name-only in `/skills`.
        if !skill.description.trim().is_empty() {
            section.push_str(&format!(
                " - {}",
                clip_skill_description(&skill.description)
            ));
        }
    }
    section.push_str(
        "\n\nWhen a user asks about available skills or capabilities, mention these skills.",
    );
    Some(section)
}

/// Detect Desktop independently of the CLI self-development flag.
pub(super) fn is_desktop_working_dir(working_dir: Option<&Path>) -> bool {
    working_dir
        .and_then(jcode_selfdev_types::desktop_repo_root)
        .is_some()
}

/// Build self-dev tools prompt section (static version without dynamic socket path)
#[cfg(test)]
pub(super) fn build_selfdev_prompt_static() -> String {
    build_selfdev_prompt_static_for_context(SelfDevProductContext::Tui)
}

/// Build self-dev tools prompt section
#[cfg(test)]
pub(super) fn build_selfdev_prompt() -> String {
    build_selfdev_prompt_for_context(SelfDevProductContext::Tui)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelfDevProductContext {
    Tui,
}

impl SelfDevProductContext {
    fn from_working_dir(_working_dir: Option<&Path>) -> Self {
        Self::Tui
    }

    fn prompt_block(self) -> &'static str {
        match self {
            Self::Tui => SELFDEV_FOCUS_TUI_PROMPT,
        }
    }
}

pub(super) fn build_selfdev_prompt_static_for_working_dir(working_dir: Option<&Path>) -> String {
    build_selfdev_prompt_static_for_context(SelfDevProductContext::from_working_dir(working_dir))
}

pub(super) fn build_selfdev_prompt_for_working_dir(working_dir: Option<&Path>) -> String {
    build_selfdev_prompt_for_context(SelfDevProductContext::from_working_dir(working_dir))
}

fn build_selfdev_prompt_static_for_context(context: SelfDevProductContext) -> String {
    build_selfdev_prompt_for_context(context).replace("__DEBUG_SOCKET_BLOCK__\n\n", "")
}

fn build_selfdev_prompt_for_context(context: SelfDevProductContext) -> String {
    let maintainer_block = if crate::config::config().selfdev.maintainer {
        SELFDEV_MAINTAINER_PROMPT
    } else {
        ""
    };
    SELFDEV_MODE_PROMPT
        .replace("__SELFDEV_MAINTAINER_BLOCK__", maintainer_block)
        .replace("__SELFDEV_PRODUCT_FOCUS__", context.prompt_block())
}
