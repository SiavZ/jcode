// Purpose: Load shared global skills, compose workspace overlays and reload files or plugin definitions.
// Invariants: Keep project entries out of shared state and restore global source precedence on reload.
// Outbound module/file tree:
// crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/plugin_commands_tests.rs
// ├── crates/jcode-base/src/skill/plugin_tests.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── crates/jcode-base/src/skill_tests/discovery.rs
// └── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
use super::*;
#[cfg(not(test))]
use std::sync::OnceLock;
use tokio::sync::RwLock;

impl SkillRegistry {
    /// Process-wide shared mutable registry used by both `skill_manage` and
    /// direct slash invocation paths. Keeping a single registry prevents slash
    /// commands from seeing a stale startup-only skill snapshot after reloads.
    ///
    /// Holds GLOBAL skills only (plugins, `~/.jcode/skills/`,
    /// `~/.agents/skills/`). Project-local skills are a per-session overlay
    /// composed at read time from the session's workspace root (issue #457);
    /// they must never enter this shared registry, and the daemon's startup
    /// cwd must never influence its contents.
    pub fn shared_registry() -> Arc<RwLock<Self>> {
        #[cfg(test)]
        {
            Arc::new(RwLock::new(Self::load_global().unwrap_or_default()))
        }

        #[cfg(not(test))]
        {
            static SHARED: OnceLock<Arc<RwLock<SkillRegistry>>> = OnceLock::new();
            SHARED
                .get_or_init(|| {
                    Arc::new(RwLock::new(
                        SkillRegistry::load_global().unwrap_or_default(),
                    ))
                })
                .clone()
        }
    }

    /// Load a process-wide shared immutable snapshot of global skills for
    /// startup paths that only need read access.
    pub fn shared_snapshot() -> Arc<Self> {
        #[cfg(test)]
        {
            Arc::new(Self::load_global().unwrap_or_default())
        }

        #[cfg(not(test))]
        {
            if let Ok(skills) = Self::shared_registry().try_read() {
                Arc::new(skills.clone())
            } else {
                Arc::new(SkillRegistry::load_global().unwrap_or_default())
            }
        }
    }

    /// Load skills from all standard locations
    pub fn load() -> Result<Self> {
        Self::load_for_working_dir(None)
    }

    /// Load only the shared global skill sources: Claude Code plugin installs,
    /// `~/.jcode/skills/`, and `~/.agents/skills/`.
    ///
    /// This is what the process-wide shared registry holds. Project-local
    /// skills are intentionally excluded: they are a per-session overlay
    /// resolved from the active session's workspace root (issue #457), never
    /// from the daemon's startup cwd, and never shared across sessions.
    pub fn load_global() -> Result<Self> {
        // First-run import from Claude Code / Codex CLI
        Self::import_from_external();

        let mut registry = Self::default();

        // Load skills provided by Claude Code plugins/marketplace installs
        // first, so explicit jcode/agents skills with the same name win below.
        if let Some(plugins_root) = Self::claude_plugins_root() {
            registry.load_plugin_skills_from_root(&plugins_root);
        }

        for plugin in crate::plugin::enabled_user_plugins() {
            registry.load_enabled_plugin(&plugin.name, &plugin.root);
        }

        for dir in Self::global_skill_dirs() {
            registry.load_from_dir(&dir)?;
        }

        Ok(registry)
    }

    /// Global skill directories, lowest precedence first: `~/.claude/skills/`,
    /// `~/.agents/skills/`, then explicitly configured `~/.jcode/skills/`.
    /// External skills are read live without copying them on every reload.
    fn global_skill_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        for rel in [".claude/skills", ".agents/skills"] {
            if let Ok(dir) = crate::storage::user_home_path(rel) {
                dirs.push(dir);
            }
        }
        if let Ok(jcode_dir) = crate::storage::jcode_dir() {
            dirs.push(jcode_dir.join("skills"));
        }
        dirs
    }

    /// Load only the project-local skill overlay for a workspace root:
    /// `./.jcode/skills/`, `./.agents/skills/`, and `./.claude/skills/`.
    ///
    /// Loaded fresh from disk on access so edits are visible without daemon
    /// restarts and two sessions in different repositories never see each
    /// other's project skills. `working_dir = None` resolves against the
    /// process cwd (single-process CLI mode).
    pub fn load_project_overlay(working_dir: Option<&Path>) -> Result<Self> {
        let mut overlay = Self::default();
        overlay.load_project_local_dirs(working_dir)?;
        Ok(overlay)
    }

    /// Merge a project-local overlay into this registry. Overlay skills win
    /// over same-named global skills, mirroring the historical load order
    /// (project dirs loaded last).
    pub fn merge_overlay(&mut self, overlay: Self) {
        for skill in overlay.skills.into_values() {
            self.insert_shared_skill(skill);
        }
        for failed in overlay.load_errors {
            if !self.load_errors.contains(&failed) {
                self.load_errors.push(failed);
            }
        }
    }

    /// Effective skills for a session: shared global skills plus the
    /// project-local overlay for the session's workspace root.
    pub fn effective_for_working_dir(base: &Self, working_dir: Option<&Path>) -> Self {
        let mut effective = base.clone();
        effective.refresh_plugins(working_dir);
        if let Ok(overlay) = Self::load_project_overlay(working_dir) {
            effective.merge_overlay(overlay);
        }
        effective
    }

    /// Load skills from all standard locations, with project-local locations
    /// resolved against an optional active session working directory.
    pub fn load_for_working_dir(working_dir: Option<&Path>) -> Result<Self> {
        let mut registry = Self::load_global()?;
        registry.refresh_plugins(working_dir);
        registry.load_project_local_dirs(working_dir)?;
        Ok(registry)
    }

    fn project_local_dir(working_dir: Option<&Path>, name: &str) -> PathBuf {
        let path = Path::new(name).join("skills");
        working_dir.map(|dir| dir.join(&path)).unwrap_or(path)
    }

    pub(super) fn load_project_local_dirs(&mut self, working_dir: Option<&Path>) -> Result<()> {
        // Later inserts win within the project: .jcode > .agents > .claude.
        // Every project source still overrides global skills.
        for scope in [".claude", ".agents", ".jcode"] {
            let dir = Self::project_local_dir(working_dir, scope);
            if dir.exists() {
                self.load_from_dir(&dir)?;
            }
        }

        Ok(())
    }

    /// Reload a specific skill by name
    pub fn reload(&mut self, name: &str) -> Result<bool> {
        // Resolve like `get` (a bare name finds `plugin:name`), keeping the key.
        let Some((key, path)) = self.get(name).map(|s| (s.name.clone(), s.path.clone())) else {
            return Ok(false);
        };
        if let Some((plugin, root)) = self.command_origins.get(&key).cloned() {
            let keys: Vec<_> = self
                .command_origins
                .iter()
                .filter(|(_, origin)| origin.0 == plugin && origin.1 == root)
                .map(|(key, _)| key.clone())
                .collect();
            for key in keys {
                self.skills.remove(&key);
                self.plugin_keys.remove(&key);
                self.command_origins.remove(&key);
            }
            self.load_enabled_plugin(&plugin, &root);
            return Ok(self.skills.contains_key(&key));
        }
        if !path.exists() {
            // Skill file was deleted
            self.skills.remove(&key);
            return Ok(false);
        }
        let mut skill = Self::parse_plugin_command(&path)?;
        // Keep the registry identity, including nested command namespaces.
        if key.contains(':') {
            skill.name = key.clone();
        }
        self.skills.remove(&key);
        self.insert_loaded_skill(skill);
        Ok(true)
    }

    /// Reload all skills from all locations
    pub fn reload_all(&mut self) -> Result<usize> {
        self.reload_global()
    }

    /// Reload the shared global skill sources (plugins, `~/.jcode/skills/`,
    /// `~/.agents/skills/`) into this registry.
    ///
    /// Project-local skills are intentionally NOT loaded here: they are a
    /// per-session overlay composed at read time via
    /// [`Self::effective_for_working_dir`], so one session's `reload_all`
    /// can never leak its project skills into the shared registry that other
    /// sessions see (issue #457).
    pub fn reload_global(&mut self) -> Result<usize> {
        // The available-skills list is embedded in the static system prompt,
        // so a reload that changes it legitimately invalidates warm KV cache
        // prefixes. Document it so the miss is attributed instead of alarmed.
        crate::cache_invalidation::record(
            "skill reload",
            "reloaded all skills; the skills list in the system prompt may have changed",
        );
        self.skills.clear();
        self.plugin_keys.clear();
        self.command_origins.clear();
        self.load_errors.clear();

        let mut count = 0;

        // Load skills provided by Claude Code plugins/marketplace installs
        // first, so explicit jcode/agents skills with the same name win below.
        if let Some(plugins_root) = Self::claude_plugins_root() {
            count += self.load_plugin_skills_from_root(&plugins_root);
        }

        for plugin in crate::plugin::enabled_user_plugins() {
            let before = self.skills.len();
            self.load_enabled_plugin(&plugin.name, &plugin.root);
            count += self.skills.len().saturating_sub(before);
        }

        for dir in Self::global_skill_dirs() {
            count += self.load_from_dir_count(&dir)?;
        }

        Ok(count)
    }
}
