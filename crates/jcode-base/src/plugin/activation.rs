// Purpose: Install, update, remove and toggle plugins and return eligible roots for the requested scope.
// Invariants: Resolve precedence before filtering disabled entries and reject ambiguous names, unsatisfied dependencies or roots outside the cache.
// Outbound module/file tree:
// crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks/observer_tests.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation_tests.rs
// ├── crates/jcode-base/src/plugin/data.rs
// ├── crates/jcode-base/src/plugin/dependency_name_tests.rs
// ├── crates/jcode-base/src/plugin/dependency_tests.rs
// ├── crates/jcode-base/src/plugin/source_tests.rs
// └── crates/jcode-base/src/plugin/tests.rs
use super::*;

impl PluginManager {
    pub fn install(&self, spec: &str, scope: PluginScope) -> Result<InstalledPlugin> {
        self.dependency_transaction(spec, scope, false)
    }
    pub fn uninstall(&self, spec: &str, scope: PluginScope) -> Result<()> {
        let _lock = self.mutation_lock()?;
        let mut r = self.read()?;
        let positions: Vec<_> = r
            .installed
            .iter()
            .enumerate()
            .filter(|(_, p)| self.applies(p) && Self::matches(p, spec, scope))
            .map(|(i, _)| i)
            .collect();
        ensure!(
            positions.len() == 1,
            "plugin not installed or ambiguous: {spec}"
        );
        r.installed.remove(positions[0]);
        self.save(&r)
    }
    fn set_enabled(&self, spec: &str, scope: PluginScope, enabled: bool) -> Result<()> {
        let _lock = self.mutation_lock()?;
        let mut r = self.read()?;
        let matches: Vec<_> = r
            .installed
            .iter_mut()
            .filter(|p| self.applies(p) && Self::matches(p, spec, scope))
            .collect();
        ensure!(
            matches.len() == 1,
            "plugin not installed or ambiguous: {spec}"
        );
        let p = matches
            .into_iter()
            .next()
            .context("matching plugin disappeared")?;
        p.enabled = enabled;
        p.automatically_disabled = false;
        let root = p.clone();
        if enabled {
            self.enable_dependency_closure(&mut r, &root)?;
        }
        self.save(&r)
    }
    pub fn enable(&self, spec: &str, scope: PluginScope) -> Result<()> {
        self.set_enabled(spec, scope, true)
    }
    pub fn disable(&self, spec: &str, scope: PluginScope) -> Result<()> {
        self.set_enabled(spec, scope, false)
    }
    pub fn update(&self, spec: &str, scope: PluginScope) -> Result<InstalledPlugin> {
        self.dependency_transaction(spec, scope, true)
    }
    pub fn enabled_roots(&self) -> Result<Vec<PluginRoot>> {
        self.roots_from(self.list()?)
    }
    pub fn enabled_user_roots(&self) -> Result<Vec<PluginRoot>> {
        self.roots_from(
            self.read()?
                .installed
                .into_iter()
                .filter(|p| p.scope == PluginScope::User)
                .collect(),
        )
    }
    fn roots_from(&self, records: Vec<InstalledPlugin>) -> Result<Vec<PluginRoot>> {
        let base = self.base().join("cache");
        let Ok(home) = self.user_root.canonicalize() else {
            return Ok(Vec::new());
        };
        let Ok(base) = base.canonicalize() else {
            return Ok(Vec::new());
        };
        if !base.starts_with(home) {
            return Ok(Vec::new());
        }
        // Apply precedence before checking enabled, so a disabled local record masks user installs.
        let chosen = dependencies::effective_records(records);
        let (satisfied, _) = dependencies::satisfied(&chosen, &base);
        let mut names = BTreeMap::<String, usize>::new();
        for p in chosen.values() {
            *names.entry(p.name.clone()).or_default() += 1;
        }
        Ok(chosen
            .into_values()
            .filter(|p| {
                p.enabled
                    && names.get(&p.name) == Some(&1)
                    && satisfied.contains(&(p.name.clone(), p.marketplace.clone()))
            })
            .filter_map(|p| {
                let Ok(root) = p.root.canonicalize() else {
                    return None;
                };
                let Ok(manifest) = Self::validate(&root) else {
                    return None;
                };
                if !root.starts_with(&base) || manifest.name != p.name {
                    return None;
                }
                Some(PluginRoot {
                    name: p.name,
                    root,
                    version: p.version,
                    marketplace: p.marketplace,
                    scope: p.scope,
                })
            })
            .collect())
    }
}
pub fn enabled_user_plugins() -> Vec<PluginRoot> {
    match crate::storage::jcode_dir()
        .and_then(|home| PluginManager::new(home, PathBuf::new()).enabled_user_roots())
    {
        Ok(roots) => roots,
        Err(error) => {
            crate::logging::warn(&format!("Unable to discover user plugins: {error}"));
            Vec::new()
        }
    }
}
pub fn enabled_plugins_for_dir(dir: &Path) -> Vec<PluginRoot> {
    match PluginManager::for_dir(dir).and_then(|m| m.enabled_roots()) {
        Ok(roots) => roots,
        Err(error) => {
            crate::logging::warn(&format!("Unable to discover project plugins: {error}"));
            Vec::new()
        }
    }
}
