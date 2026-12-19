// Purpose: Refresh plugin contributions and resolve installed Claude manifests or bounded fallback scans.
// Invariants: Preserve explicit skills, check file containment and let real skills win over matching commands.
// Outbound module/file tree:
// crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin_components.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill/plugin_commands.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/plugin_commands_tests.rs
// └── crates/jcode-base/src/skill_tests/plugins.rs
use super::parse::description_from_body;
use super::*;

/// Maximum directory depth scanned under a Claude Code plugin root when
/// looking for `skills/<name>/SKILL.md` entries. Plugin layouts vary across
/// Claude Code versions (`cache/<marketplace>/<plugin>/<version>/skills/...`,
/// `repos/<owner>/<repo>/skills/...`, nested `.claude/skills/...`), so we scan
/// defensively but with a bound to avoid walking arbitrarily deep trees.
const PLUGIN_SCAN_MAX_DEPTH: usize = 5;

impl SkillRegistry {
    /// Refresh only plugin-owned entries. Never trust a startup snapshot for
    /// enable/disable/uninstall: plugin state and scope are resolved on access.
    pub(super) fn refresh_plugins(&mut self, working_dir: Option<&Path>) {
        for key in self.plugin_keys.drain() {
            self.skills.remove(&key);
            self.command_origins.remove(&key);
        }
        let explicit = std::mem::take(&mut self.skills);
        if let Some(root) = Self::claude_plugins_root() {
            self.load_plugin_skills_from_root(&root);
        }
        let cwd = working_dir
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok());
        if let Some(cwd) = cwd {
            for plugin in crate::plugin::enabled_plugins_for_dir(&cwd) {
                self.load_enabled_plugin(&plugin.name, &plugin.root);
            }
        }
        for (name, skill) in explicit {
            self.plugin_keys.remove(&name);
            self.command_origins.remove(&name);
            self.skills.insert(name, skill);
        }
    }

    pub(super) fn load_enabled_plugin(&mut self, name: &str, root: &Path) {
        use crate::plugin_components::{component_paths, markdown_files};
        // Claude also accepts a plugin-root skill when the conventional
        // skills directory is absent. Explicit extra skill directories remain
        // additive to this default source.
        if !root.join("skills").is_dir() && root.join("SKILL.md").is_file() {
            self.load_plugin_skill_file(name, root, &root.join("SKILL.md"));
        }
        // Legacy commands share slash invocation with skills. Prefer a skill
        // when both components deliberately define the same qualified name.
        for component in component_paths(root, "commands") {
            for (command, path) in markdown_files(&component) {
                if let Ok(mut skill) = Self::parse_plugin_command(&path) {
                    skill.name = format!("{name}:{command}");
                    self.plugin_keys.insert(skill.name.clone());
                    self.insert_loaded_skill(skill);
                }
            }
        }
        self.load_declared_commands(name, root);
        for component in component_paths(root, "skills") {
            if component.join("SKILL.md").is_file() {
                self.load_plugin_skill_file(name, root, &component.join("SKILL.md"));
            } else if let Ok(entries) = std::fs::read_dir(component) {
                let mut entries: Vec<_> = entries.flatten().collect();
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    self.load_plugin_skill_file(name, root, &entry.path().join("SKILL.md"));
                }
            }
        }
    }

    fn load_plugin_skill_file(&mut self, name: &str, root: &Path, file: &Path) {
        let (Ok(root), Ok(file)) = (root.canonicalize(), file.canonicalize()) else {
            return;
        };
        if !file.starts_with(root) || !file.is_file() {
            return;
        }
        if let Ok(mut skill) = Self::parse_skill(&file) {
            skill.name = format!("{name}:{}", skill.name);
            self.command_origins.remove(&skill.name);
            self.plugin_keys.insert(skill.name.clone());
            self.insert_loaded_skill(skill);
        }
    }

    pub(super) fn parse_plugin_command(path: &Path) -> Result<Skill> {
        let source = std::fs::read_to_string(path)?;
        if source.trim_start().starts_with("---") {
            return Self::parse_skill(path);
        }
        Ok(Skill {
            name: path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_owned(),
            description: description_from_body(&source),
            allowed_tools: None,
            disable_model_invocation: false,
            content: source,
            path: path.to_owned(),
            search_text: std::sync::OnceLock::new(),
        })
    }

    /// Root of the Claude Code plugin store (`~/.claude/plugins`), if present.
    pub(super) fn claude_plugins_root() -> Option<PathBuf> {
        crate::storage::user_home_path(".claude/plugins")
            .ok()
            .filter(|p| p.is_dir())
    }

    /// Load skills provided by Claude Code plugins under `plugins_root`.
    /// Returns the number of skills loaded. Errors are skipped so a broken
    /// plugin never prevents jcode's own skills from loading.
    pub(super) fn load_plugin_skills_from_root(&mut self, plugins_root: &Path) -> usize {
        let mut count = 0;
        for (dir, plugin) in Self::plugin_skill_dirs_under(plugins_root) {
            count += self
                .load_from_dir_prefixed(&dir, Some(&plugin))
                .unwrap_or(0);
        }
        count
    }

    /// Discover the `skills/` directory of each Claude Code plugin under the
    /// given plugins root (normally `~/.claude/plugins`), with the plugin name
    /// its skills are namespaced under (`plugin:skill`, as in Claude Code).
    ///
    /// Like Claude Code, only `<plugin root>/skills` is loaded: nested trees
    /// such as a plugin's `template/skills` are files it installs elsewhere,
    /// not skills of its own.
    ///
    /// Sources, in order of trust:
    /// - `installed_plugins.json` install paths (current Claude Code layout,
    ///   pointing into `cache/<marketplace>/<plugin>/<version>/`).
    /// - `repos/` checkouts (legacy plugin layout).
    /// - `cache/` as a fallback only when the manifest is missing/unparsable,
    ///   since the cache holds installed plugins.
    ///
    /// `marketplaces/` is intentionally not scanned: it mirrors the full
    /// marketplace catalog, including plugins the user never installed.
    pub(super) fn plugin_skill_dirs_under(plugins_root: &Path) -> Vec<(PathBuf, String)> {
        if !plugins_root.is_dir() {
            return Vec::new();
        }

        let manifest = Self::installed_plugin_paths(&plugins_root.join("installed_plugins.json"));
        let mut scan_roots = Vec::new();
        // Scan the cache only without a readable manifest: a manifest whose
        // plugins are all disabled must not bring every cached plugin back.
        if manifest.is_none() {
            scan_roots.push(plugins_root.join("cache"));
        }
        let mut plugin_roots: std::collections::BTreeSet<PathBuf> =
            manifest.unwrap_or_default().into_iter().collect();
        scan_roots.push(plugins_root.join("repos"));
        for root in scan_roots.iter().filter(|root| root.is_dir()) {
            Self::collect_plugin_roots(root, PLUGIN_SCAN_MAX_DEPTH, &mut plugin_roots);
        }
        plugin_roots
            .into_iter()
            .filter(|root| Self::dir_contains_skill(&root.join("skills")))
            .map(|root| (root.join("skills"), Self::plugin_name(&root)))
            .collect()
    }

    /// A plugin's name: `.claude-plugin/plugin.json` `name`, else its
    /// directory, skipping a version directory (`cache/<market>/<plugin>/1.2.0`).
    fn plugin_name(root: &Path) -> String {
        let manifest_name = std::fs::read_to_string(root.join(".claude-plugin/plugin.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|manifest| manifest.get("name")?.as_str().map(str::to_string))
            .filter(|name| !name.trim().is_empty());
        if let Some(name) = manifest_name {
            return name;
        }
        let dir_name = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let name = dir_name(root);
        let looks_like_version = name.starts_with(|ch: char| ch.is_ascii_digit())
            || (name.len() >= 7 && name.chars().all(|ch| ch.is_ascii_hexdigit()));
        match root.parent() {
            Some(parent) if looks_like_version => dir_name(parent),
            _ => name,
        }
    }

    /// Parse install paths from a Claude Code `installed_plugins.json`
    /// manifest. Tolerates both a list of installs per plugin (version 2) and
    /// a single install object, and skips paths that no longer exist.
    fn installed_plugin_paths(manifest: &Path) -> Option<Vec<PathBuf>> {
        let raw = std::fs::read_to_string(manifest).ok()?;
        let value = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
        let plugins = value.get("plugins")?.as_object()?;

        // Claude Code's `enabledPlugins` switch: an explicit `false` turns the
        // plugin (and so its skills) off.
        let enabled: serde_json::Map<String, serde_json::Value> =
            crate::storage::user_home_path(".claude/settings.json")
                .ok()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|settings| settings.get("enabledPlugins")?.as_object().cloned())
                .unwrap_or_default();
        let mut paths = Vec::new();
        for (key, installs) in plugins {
            if enabled.get(key).and_then(|value| value.as_bool()) == Some(false) {
                continue;
            }
            let installs: Vec<&serde_json::Value> = match installs {
                serde_json::Value::Array(list) => list.iter().collect(),
                other => vec![other],
            };
            for install in installs {
                if let Some(path) = install.get("installPath").and_then(|p| p.as_str()) {
                    let path = PathBuf::from(path);
                    if path.is_dir() {
                        paths.push(path);
                    }
                }
            }
        }
        Some(paths)
    }

    /// Recursively collect plugin roots (a directory with a
    /// `.claude-plugin/plugin.json` manifest or its own `skills/<name>/SKILL.md`),
    /// up to `depth` levels below `root`. A plugin's subtree is never searched.
    fn collect_plugin_roots(
        root: &Path,
        depth: usize,
        out: &mut std::collections::BTreeSet<PathBuf>,
    ) {
        if depth == 0 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || path.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == ".git" || name == "node_modules" {
                continue;
            }
            if path.join(".claude-plugin/plugin.json").is_file()
                || Self::dir_contains_skill(&path.join("skills"))
            {
                out.insert(path);
                continue;
            }
            Self::collect_plugin_roots(&path, depth - 1, out);
        }
    }

    /// True if `dir` has at least one immediate subdirectory with a SKILL.md.
    fn dir_contains_skill(dir: &Path) -> bool {
        std::fs::read_dir(dir).ok().is_some_and(|entries| {
            entries
                .flatten()
                .any(|e| e.path().join("SKILL.md").is_file())
        })
    }
}
