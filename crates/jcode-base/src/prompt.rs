// Purpose: Assemble full or cacheable split prompts from selected instructions, skills, capabilities and turn context.
// Invariants: Keep memory and active skills in the dynamic split and use frozen instructions when supplied.
// Outbound module/file tree:
// crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/instruction_sources.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/prompt/session.rs
// ├── crates/jcode-base/src/prompt_tests.rs
// └── crates/jcode-base/src/util.rs
// Inbound consuming file tree:
// crates/jcode-base/src/prompt.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_announcements.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/mission.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_host.rs
// ├── crates/jcode-app-core/src/tool/communicate_schema_tests.rs
// ├── crates/jcode-base/src/config_tests/persistence.rs
// ├── crates/jcode-base/src/instruction_sources_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/prompt_tests.rs
// ├── crates/jcode-base/src/prompt_tests/agents.rs
// ├── crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-base/tests/prompt_guidance_integration.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/commands_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── src/bin/tui_bench/bench_state.rs
// └── src/bin/tui_bench/tui_state.rs
//! System prompt management

use std::path::Path;

mod guidance;
mod sections;
mod session;

pub use guidance::*;
pub use sections::*;
pub use session::*;

/// Split system prompt for efficient caching
/// Static content is cached, dynamic content is not
#[derive(Debug, Clone, Default)]
pub struct SplitSystemPrompt {
    /// Static content that should be cached (instruction files, base prompt, skills)
    pub static_part: String,
    /// Dynamic turn context that changes per request (memory, active skill, reminders)
    pub dynamic_part: String,
}

impl SplitSystemPrompt {
    pub fn chars(&self) -> usize {
        match (self.static_part.is_empty(), self.dynamic_part.is_empty()) {
            (true, true) => 0,
            (false, true) => self.static_part.len(),
            (true, false) => self.dynamic_part.len(),
            (false, false) => self.static_part.len() + 2 + self.dynamic_part.len(),
        }
    }

    pub fn estimated_tokens(&self) -> usize {
        crate::util::estimate_tokens(&if self.static_part.is_empty() {
            self.dynamic_part.clone()
        } else if self.dynamic_part.is_empty() {
            self.static_part.clone()
        } else {
            format!("{}\n\n{}", self.static_part, self.dynamic_part)
        })
    }
}

/// Build the full system prompt with static context.
pub fn build_system_prompt(skill_prompt: Option<&str>, available_skills: &[SkillInfo]) -> String {
    build_system_prompt_with_selfdev(skill_prompt, available_skills, false)
}

/// Build the full system prompt with optional self-dev tools
pub fn build_system_prompt_with_selfdev(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
) -> String {
    let (prompt, _) = build_system_prompt_with_context(skill_prompt, available_skills, is_selfdev);
    prompt
}

/// Build the full system prompt and return context info about what was loaded
pub fn build_system_prompt_with_context(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
) -> (String, ContextInfo) {
    build_system_prompt_with_context_and_memory(skill_prompt, available_skills, is_selfdev, None)
}

/// Build the full system prompt with optional memory section and return context info
pub fn build_system_prompt_with_context_and_memory(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
) -> (String, ContextInfo) {
    build_system_prompt_full(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        None,
    )
}

/// Build the full system prompt with working directory support for loading context files
pub fn build_system_prompt_full(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
) -> (String, ContextInfo) {
    build_system_prompt_full_with_capabilities(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        PromptCapabilities::current(),
    )
}

pub fn build_system_prompt_full_with_capabilities(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    capabilities: PromptCapabilities,
) -> (String, ContextInfo) {
    let mut parts = base_system_prompt_parts(capabilities, working_dir);
    let mut info = ContextInfo {
        system_prompt_chars: parts.join("\n\n").len(),
        ..Default::default()
    };

    // Desktop checkout identity takes precedence over the CLI self-dev flag.
    if is_desktop_working_dir(working_dir) {
        info.selfdev_chars = DESKTOP_SELFDEV_MODE_PROMPT.len();
        parts.push(DESKTOP_SELFDEV_MODE_PROMPT.to_string());
    } else if is_selfdev {
        let selfdev_prompt = build_selfdev_prompt_for_working_dir(working_dir);
        info.selfdev_chars = selfdev_prompt.len();
        parts.push(selfdev_prompt);
    }

    // Add AGENTS.md instructions with tracking (from working_dir or cwd)
    let (md_content, md_info) = load_agents_md_files_from_dir(working_dir);
    if let Some(content) = md_content {
        parts.push(content);
    }
    // Merge file info
    info.has_project_agents_md = md_info.has_project_agents_md;
    info.project_agents_md_chars = md_info.project_agents_md_chars;
    info.has_global_agents_md = md_info.has_global_agents_md;
    info.global_agents_md_chars = md_info.global_agents_md_chars;

    // Add optional prompt overlays from ~/.jcode/ and ./.jcode/
    let (overlay_content, overlay_chars) = load_prompt_overlay_files_from_dir(working_dir);
    if let Some(content) = overlay_content {
        info.prompt_overlay_chars = overlay_chars;
        parts.push(content);
    }

    // Add optional preferred-tool guidance from ~/.jcode/ and ./.jcode/
    let (preferred_tools_content, preferred_tools_chars) =
        load_preferred_tools_files_from_dir(working_dir);
    if let Some(content) = preferred_tools_content {
        info.preferred_tools_chars = preferred_tools_chars;
        parts.push(content);
    }

    if let Some(memory) = memory_prompt {
        info.memory_chars = memory.len();
        parts.push(memory.to_string());
    }

    // Add available skills list
    if let Some(skills_section) = build_available_skills_section(available_skills) {
        info.skills_chars = skills_section.len();
        parts.push(skills_section);
    }

    // Add active skill prompt
    if let Some(skill) = skill_prompt {
        parts.push(format!("# Active Skill\n\n{}", skill));
    }

    let prompt = parts.join("\n\n");
    info.total_chars = prompt.len();

    (prompt, info)
}

/// Build system prompt split into static (cacheable) and dynamic parts
/// This improves cache hit rate by keeping frequently-changing content separate
pub fn build_system_prompt_split(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
) -> (SplitSystemPrompt, ContextInfo) {
    build_system_prompt_split_with_capabilities(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        PromptCapabilities::current(),
    )
}

pub fn build_system_prompt_split_with_capabilities(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    capabilities: PromptCapabilities,
) -> (SplitSystemPrompt, ContextInfo) {
    let agents_md = load_agents_md_files_from_dir(working_dir);
    build_system_prompt_split_with_capabilities_and_agents_md(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        capabilities,
        agents_md,
    )
}

/// Build a split prompt using an already captured AGENTS.md snapshot.
///
/// Long-lived agents use this to keep their provider-cache prefix stable when a
/// tool edits AGENTS.md during the session. New sessions still capture the
/// latest instructions.
pub fn build_system_prompt_split_with_agents_md(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    agents_md: (Option<String>, ContextInfo),
) -> (SplitSystemPrompt, ContextInfo) {
    build_system_prompt_split_with_capabilities_and_agents_md(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        PromptCapabilities::current(),
        agents_md,
    )
}

/// Build the normal harness prompt using only explicitly selected instruction
/// snapshots. An empty slice keeps the built-in base and no user file guidance.
pub fn build_system_prompt_split_with_instruction_sources(
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    sources: &[crate::instruction_sources::InstructionSourceSnapshot],
) -> (SplitSystemPrompt, ContextInfo) {
    use crate::instruction_sources::{InstructionSourceKind, formatted_content};
    let mut info = ContextInfo::default();
    for source in sources
        .iter()
        .filter(|source| source.kind == InstructionSourceKind::AgentsMd)
    {
        if source.priority == 0 {
            info.has_project_agents_md = true;
            info.project_agents_md_chars += source.content.len();
        } else {
            info.has_global_agents_md = true;
            info.global_agents_md_chars += source.content.len();
        }
    }
    let agents_md = (
        formatted_content(sources, InstructionSourceKind::AgentsMd).0,
        info,
    );
    build_system_prompt_split_from_sources(
        None,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        PromptCapabilities::current(),
        agents_md,
        Some(sources),
    )
}

fn build_system_prompt_split_with_capabilities_and_agents_md(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    capabilities: PromptCapabilities,
    agents_md: (Option<String>, ContextInfo),
) -> (SplitSystemPrompt, ContextInfo) {
    build_system_prompt_split_from_sources(
        skill_prompt,
        available_skills,
        is_selfdev,
        memory_prompt,
        working_dir,
        capabilities,
        agents_md,
        None,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the prompt sources passed by the public builder"
)]
fn build_system_prompt_split_from_sources(
    skill_prompt: Option<&str>,
    available_skills: &[SkillInfo],
    is_selfdev: bool,
    memory_prompt: Option<&str>,
    working_dir: Option<&Path>,
    capabilities: PromptCapabilities,
    agents_md: (Option<String>, ContextInfo),
    sources: Option<&[crate::instruction_sources::InstructionSourceSnapshot]>,
) -> (SplitSystemPrompt, ContextInfo) {
    use crate::instruction_sources::{InstructionSourceKind, first_content, formatted_content};
    let mut static_parts = match sources {
        None => base_system_prompt_parts(capabilities, working_dir),
        Some(sources) => {
            let base = first_content(sources, InstructionSourceKind::SystemPrompt)
                .unwrap_or(DEFAULT_SYSTEM_PROMPT)
                .trim()
                .to_owned();
            let mut parts = vec![base];
            if capabilities.mermaid {
                parts.push(MERMAID_PROMPT.to_string());
            }
            parts
        }
    };
    let mut dynamic_parts = Vec::new();
    let mut info = ContextInfo {
        system_prompt_chars: static_parts.join("\n\n").len(),
        ..Default::default()
    };

    // === STATIC CONTENT (cacheable) ===

    // Keep Desktop guidance cacheable and separate from CLI self-development.
    if is_desktop_working_dir(working_dir) {
        info.selfdev_chars = DESKTOP_SELFDEV_MODE_PROMPT.len();
        static_parts.push(DESKTOP_SELFDEV_MODE_PROMPT.to_string());
    } else if is_selfdev {
        let selfdev_prompt = build_selfdev_prompt_static_for_working_dir(working_dir);
        info.selfdev_chars = selfdev_prompt.len();
        static_parts.push(selfdev_prompt);
    }

    // Add AGENTS.md instructions (static per project)
    let (md_content, md_info) = agents_md;
    if let Some(content) = md_content {
        static_parts.push(content);
    }
    info.has_project_agents_md = md_info.has_project_agents_md;
    info.project_agents_md_chars = md_info.project_agents_md_chars;
    info.has_global_agents_md = md_info.has_global_agents_md;
    info.global_agents_md_chars = md_info.global_agents_md_chars;

    // Add optional prompt overlays from ~/.jcode/ and ./.jcode/
    let (overlay_content, overlay_chars) = match sources {
        Some(sources) => formatted_content(sources, InstructionSourceKind::PromptOverlay),
        None => load_prompt_overlay_files_from_dir(working_dir),
    };
    if let Some(content) = overlay_content {
        info.prompt_overlay_chars = overlay_chars;
        static_parts.push(content);
    }

    // Add optional preferred-tool guidance (static per project/user)
    let (preferred_tools_content, preferred_tools_chars) = match sources {
        Some(sources) => formatted_content(sources, InstructionSourceKind::PreferredTools),
        None => load_preferred_tools_files_from_dir(working_dir),
    };
    if let Some(content) = preferred_tools_content {
        info.preferred_tools_chars = preferred_tools_chars;
        static_parts.push(content);
    }

    // Add available skills list (fairly static)
    if let Some(skills_section) = build_available_skills_section(available_skills) {
        info.skills_chars = skills_section.len();
        static_parts.push(skills_section);
    }

    // === TURN CONTEXT (not cached) ===

    // Memory prompt (changes per conversation)
    if let Some(memory) = memory_prompt {
        info.memory_chars = memory.len();
        dynamic_parts.push(memory.to_string());
    }

    // Active skill prompt (changes per skill invocation)
    if let Some(skill) = skill_prompt {
        dynamic_parts.push(format!("# Active Skill\n\n{}", skill));
    }

    let static_part = static_parts.join("\n\n");
    let dynamic_part = dynamic_parts.join("\n\n");
    info.total_chars = static_part.len() + dynamic_part.len();

    (
        SplitSystemPrompt {
            static_part,
            dynamic_part,
        },
        info,
    )
}

#[cfg(test)]
#[path = "prompt_tests.rs"]
mod prompt_tests;
