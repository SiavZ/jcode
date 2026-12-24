// Purpose: Store immutable skill definitions, resolve names and construct prompts and searchable memory entries.
// Invariants: Maintain sorted listings, reject ambiguous bare names and initialize normalized search text lazily.
// Outbound module/file tree:
// crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/skill/endorsed.rs
// ├── crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/skill/invocation.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill/plugin_commands.rs
// ├── crates/jcode-base/src/skill/plugin_tests.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/skill.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/tool/batch_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/skill.rs
// ├── crates/jcode-app-core/src/tool/skill_generation.rs
// ├── crates/jcode-app-core/src/tool/skill_generation_tests.rs
// ├── crates/jcode-app-core/src/tool/skill_tests.rs
// ├── crates/jcode-app-core/src/tool/tests_additional_tests.rs
// ├── crates/jcode-app-core/src/tool/tests_part_03.rs
// ├── crates/jcode-app-core/src/tool/tests_part_04.rs
// ├── crates/jcode-base/src/extension_runtime/manifest.rs
// ├── crates/jcode-base/src/extension_runtime/native.rs
// ├── crates/jcode-base/src/extension_runtime/native_tests.rs
// ├── crates/jcode-base/src/extension_runtime/tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory/ranking_tests.rs
// ├── crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/skill/invocation.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill/plugin_commands.rs
// ├── crates/jcode-base/src/skill/plugin_commands_tests.rs
// ├── crates/jcode-base/src/skill/plugin_tests.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/skill/preparation.rs
// ├── crates/jcode-base/src/skill/preparation_tests.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── crates/jcode-base/src/skill_tests/discovery.rs
// ├── crates/jcode-base/src/skill_tests/frontmatter.rs
// ├── crates/jcode-base/src/skill_tests/plugins.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── src/cli/acp/session_wire.rs
// ├── src/cli/acp/tests/slash_commands.rs
// └── src/cli/startup.rs
use anyhow::Result;
use chrono::Utc;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod endorsed;
mod import;
mod invocation;
mod loading;
mod parse;
mod plugin_commands;
#[cfg(test)]
mod plugin_tests;
mod plugins;

pub use endorsed::{ENDORSED_SKILLS, EndorsedSkill, endorsed_skills};
pub use invocation::SkillInvocation;

/// A skill definition from SKILL.md
#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub allowed_tools: Option<Vec<String>>,
    /// `disable-model-invocation: true`: only the user can run it via `/name`;
    /// it is left out of the model's skill list (Claude Code semantics).
    pub disable_model_invocation: bool,
    pub content: String,
    pub path: PathBuf,
    /// Normalized search text, built on first use. Normalizing every skill
    /// body eagerly dominated `load_global` (the TUI loads it before its first
    /// frame), yet only memory-entry conversion ever reads it.
    search_text: std::sync::OnceLock<String>,
}

#[derive(Debug, Deserialize)]
struct SkillFrontmatter {
    /// Optional like in Claude Code: defaults to the skill's directory name.
    name: Option<String>,
    /// Optional like in Claude Code: defaults to the body's first line.
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "allowed-tools")]
    allowed_tools: Option<AllowedTools>,
    #[serde(rename = "disable-model-invocation", default)]
    disable_model_invocation: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AllowedTools {
    CommaDelimited(String),
    Sequence(Vec<String>),
}

/// Registry of available skills
#[derive(Debug, Default, Clone)]
pub struct SkillRegistry {
    // Snapshots keep independent maps but share immutable skill definitions.
    skills: HashMap<String, Arc<Skill>>,
    /// Keys inserted by plugin discovery, refreshed per workspace access.
    plugin_keys: std::collections::HashSet<String>,
    command_origins: HashMap<String, (String, PathBuf)>,
    // SKILL.md files that were found but could not be loaded, so reloads and
    // listings can say why a skill is missing instead of omitting it silently.
    load_errors: Vec<SkillLoadError>,
}

/// A `SKILL.md` that was discovered but rejected while loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillLoadError {
    pub path: PathBuf,
    pub error: String,
}

impl SkillRegistry {
    /// `SKILL.md` files that were found but could not be loaded, sorted by
    /// path for stable output.
    pub fn load_errors(&self) -> Vec<&SkillLoadError> {
        let mut errors: Vec<&SkillLoadError> = self.load_errors.iter().collect();
        errors.sort_by(|a, b| a.path.cmp(&b.path));
        errors
    }

    /// Get a skill by name. A bare name also finds a plugin's `plugin:name`
    /// skill when exactly one plugin provides it, so `/ponytail` keeps working
    /// next to Claude Code's `/ponytail:ponytail`.
    pub fn get(&self, name: &str) -> Option<&Skill> {
        if let Some(skill) = self.skills.get(name) {
            return Some(skill.as_ref());
        }
        if name.contains(':') {
            return None;
        }
        let mut matches = self.skills.iter().filter_map(|(key, skill)| {
            key.split_once(':')
                .is_some_and(|(_, short)| short == name)
                .then_some(skill.as_ref())
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    /// List all available skills.
    ///
    /// Sorted by skill name so the ordering is deterministic. The backing store
    /// is a `HashMap`, whose iteration order is randomized per instance; without
    /// this sort, two snapshots of the same skill set (e.g. the lock-contended
    /// `self.skills.clone()` fallback in `current_skills_snapshot`) could emit
    /// the "Available Skills" prompt section in different orders. That produces a
    /// system prompt with identical length but different bytes, silently busting
    /// the Anthropic strict-prefix KV cache mid-conversation.
    pub fn list(&self) -> Vec<&Skill> {
        let mut skills: Vec<&Skill> = self.skills.values().map(Arc::as_ref).collect();
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        skills
    }

    fn insert_loaded_skill(&mut self, skill: Skill) {
        self.insert_shared_skill(Arc::new(skill));
    }

    fn insert_shared_skill(&mut self, skill: Arc<Skill>) {
        if let Some(shadowed) = self.skills.get(&skill.name)
            && shadowed.path != skill.path
        {
            crate::logging::warn(&format!(
                "Skill '{}' from '{}' shadows '{}'",
                skill.name,
                skill.path.display(),
                shadowed.path.display()
            ));
        }
        self.skills.insert(skill.name.clone(), skill);
    }

    /// Return true if a skill with the given name is currently loaded.
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

impl Skill {
    /// Get the full prompt content for this skill
    pub fn get_prompt(&self) -> String {
        format!(
            "# Skill: {}\n\n{}\n\n{}",
            self.name, self.description, self.content
        )
    }

    /// The skill as delivered when invoked, Claude Code style: the base
    /// directory first so relative files (`scripts/`, `reference.md`) resolve,
    /// then the body with `$ARGUMENTS` and `${CLAUDE_SKILL_DIR}` filled in.
    pub fn invocation_text(&self, args: &str) -> String {
        let dir = self
            .path
            .parent()
            .map(|dir| dir.display().to_string())
            .unwrap_or_else(|| ".".to_string());
        let plugin_root = self
            .path
            .ancestors()
            .skip(1)
            .find(|path| path.join(".claude-plugin/plugin.json").is_file())
            .map(|path| path.display().to_string());
        let body = self
            .content
            .replace("${CLAUDE_SKILL_DIR}", &dir)
            .replace("$ARGUMENTS", args);
        let body = match plugin_root {
            Some(root) => body.replace("${CLAUDE_PLUGIN_ROOT}", &root),
            None => body,
        };
        format!("Base directory for this skill: {dir}\n\n{body}")
    }

    /// Load additional files from the skill directory
    pub fn load_file(&self, filename: &str) -> Result<String> {
        let skill_dir = self
            .path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("No parent dir"))?;
        let file_path = skill_dir.join(filename);
        Ok(std::fs::read_to_string(file_path)?)
    }

    pub fn as_memory_entry(&self) -> crate::memory::MemoryEntry {
        let now = Utc::now() - chrono::Duration::days(365);
        let mut entry = crate::memory::MemoryEntry::new(
            crate::memory::MemoryCategory::Custom("Skills".to_string()),
            format!(
                "Use skill `/{} ` when relevant.\n\n{}",
                self.name,
                self.get_prompt()
            ),
        )
        .with_id(format!("skill:{}", self.name))
        .with_tags(vec!["skill".to_string(), self.name.clone()])
        .with_source("skill_registry")
        .with_trust(crate::memory::TrustLevel::Medium)
        .with_timestamps(now, now);
        // Use the precomputed skill search text rather than the tag-derived one.
        entry.search_text = self
            .search_text
            .get_or_init(|| build_skill_search_text(&self.name, &self.description, &self.content))
            .clone();
        entry
    }
}

fn build_skill_search_text(name: &str, description: &str, content: &str) -> String {
    normalize_skill_search_text(&format!("{}\n{}\n{}", name, description, content))
}

fn normalize_skill_search_text(text: &str) -> String {
    // Single pass: lowercase, map non-alphanumerics to separators, and
    // collapse whitespace runs. Equivalent to lowercase -> map -> split -> join.
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        } else {
            pending_space = true;
        }
    }
    out
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;
