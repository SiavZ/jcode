// Purpose: Manage local and remote marketplaces, scoped records and the registry generation counter.
// Invariants: Lock mutations, validate managed directories and catalog names, and advance the generation only after atomic persistence.
// Outbound module/file tree:
// crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/data.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/dependency_tests.rs
// ├── crates/jcode-base/src/plugin/source.rs
// ├── crates/jcode-base/src/plugin/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin.rs
// ├── crates/jcode-app-core/src/tool/lsp.rs
// ├── crates/jcode-app-core/src/tool/lsp/config.rs
// ├── crates/jcode-app-core/src/tool/lsp_special_file_tests.rs
// ├── crates/jcode-app-core/src/tool/lsp_tests.rs
// ├── crates/jcode-app-core/src/tool/plugin_mcp_refresh.rs
// ├── crates/jcode-app-core/src/tool/skill_generation.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile_plugin_tests.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks/observer_tests.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/activation_tests.rs
// ├── crates/jcode-base/src/plugin/data.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/plugin/dependency_name_tests.rs
// ├── crates/jcode-base/src/plugin/dependency_tests.rs
// ├── crates/jcode-base/src/plugin/source_tests.rs
// ├── crates/jcode-base/src/plugin/tests.rs
// ├── crates/jcode-base/src/plugin_components_tests_fixture.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/plugin_commands_tests.rs
// ├── crates/jcode-base/src/skill/plugin_tests.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// └── crates/jcode-tui/src/tui/dialog_plugin_tests.rs
//! Claude-compatible plugin marketplaces and scoped, explicit install registry.
//! Discovery never fetches repositories or writes configuration.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

mod source;
use source::*;

mod activation;
pub use activation::{enabled_plugins_for_dir, enabled_user_plugins};
#[path = "plugin/dependencies.rs"]
mod dependencies;

#[path = "plugin/data.rs"]
mod data;
pub use data::{data_path, prepare_data_dir};

static GENERATION: AtomicU64 = AtomicU64::new(0);
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}
pub fn invalidate_cache() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginScope {
    #[default]
    User,
    Project,
    Local,
}
impl std::fmt::Display for PluginScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::User => "user",
            Self::Project => "project",
            Self::Local => "local",
        })
    }
}
impl std::str::FromStr for PluginScope {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "user" => Ok(Self::User),
            "project" => Ok(Self::Project),
            "local" => Ok(Self::Local),
            _ => bail!("invalid plugin scope: {s}"),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginRoot {
    pub name: String,
    pub root: PathBuf,
    pub version: Option<String>,
    pub marketplace: String,
    pub scope: PluginScope,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marketplace {
    pub name: String,
    pub source: String,
    pub root: PathBuf,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AvailablePlugin {
    pub name: String,
    pub marketplace: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub source: serde_json::Value,
    #[serde(default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub name: String,
    pub marketplace: String,
    pub version: Option<String>,
    pub root: PathBuf,
    pub scope: PluginScope,
    pub enabled: bool,
    #[serde(default)]
    pub automatically_disabled: bool,
    #[serde(default)]
    pub project: Option<PathBuf>,
}
#[derive(Default, Serialize, Deserialize)]
struct Registry {
    #[serde(default)]
    marketplaces: BTreeMap<String, Marketplace>,
    #[serde(default)]
    installed: Vec<InstalledPlugin>,
}
#[derive(Deserialize)]
struct Catalog {
    name: String,
    plugins: Vec<CatalogPlugin>,
    #[serde(default, rename = "allowCrossMarketplaceDependenciesOn")]
    allow_cross_marketplace_dependencies_on: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct CatalogPlugin {
    name: String,
    source: serde_json::Value,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Debug)]
pub struct PluginManager {
    user_root: PathBuf,
    project_dir: PathBuf,
}
impl PluginManager {
    pub fn new(user_root: PathBuf, project_dir: PathBuf) -> Self {
        Self {
            user_root,
            project_dir: fs::canonicalize(&project_dir).unwrap_or(project_dir),
        }
    }
    pub fn for_dir(dir: &Path) -> Result<Self> {
        let home = crate::storage::jcode_dir()?;
        Ok(Self::new(
            home,
            fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()),
        ))
    }
    fn base(&self) -> PathBuf {
        self.user_root.join("plugins")
    }
    fn ensure_owned_dirs(&self, relative: &Path) -> Result<()> {
        fs::create_dir_all(&self.user_root)?;
        let mut path = self.user_root.canonicalize()?;
        for part in relative.components() {
            ensure!(matches!(part, Component::Normal(_)), "invalid managed path");
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(meta) => ensure!(
                    meta.is_dir() && !meta.file_type().is_symlink(),
                    "managed plugin directory is not a plain directory"
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if let Err(e) = fs::create_dir(&path) {
                        if e.kind() != std::io::ErrorKind::AlreadyExists {
                            return Err(e.into());
                        }
                        let meta = fs::symlink_metadata(&path)?;
                        ensure!(
                            meta.is_dir() && !meta.file_type().is_symlink(),
                            "managed directory replaced during creation"
                        );
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    fn mutation_lock(&self) -> Result<fs::File> {
        self.ensure_owned_dirs(Path::new("plugins"))?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.base().join("registry.lock"))?;
        file.lock()?;
        Ok(file)
    }
    fn read(&self) -> Result<Registry> {
        read_json_or_default(&self.base().join("registry.json"))
    }
    fn save(&self, r: &Registry) -> Result<()> {
        atomic_json(&self.base().join("registry.json"), r)?;
        invalidate_cache();
        Ok(())
    }
    pub fn list_marketplaces(&self) -> Result<Vec<Marketplace>> {
        Ok(self.read()?.marketplaces.into_values().collect())
    }
    pub fn add_marketplace(&self, source: &str) -> Result<Marketplace> {
        let staged = tempfile::tempdir()?;
        let root = acquire(source, &staged.path().join("source"))?;
        let catalog = read_catalog(&root)?;
        safe_name(&catalog.name)?;
        let _lock = self.mutation_lock()?;
        let mut r = self.read()?;
        ensure!(
            !r.marketplaces.contains_key(&catalog.name),
            "marketplace already registered: {}",
            catalog.name
        );
        let target = self.base().join("marketplaces").join(format!(
            "{}-{}",
            catalog.name,
            uuid::Uuid::new_v4()
        ));
        self.ensure_owned_dirs(Path::new("plugins/marketplaces"))?;
        publish_tree(&root, &target)?;
        let entry = Marketplace {
            name: catalog.name,
            source: if source_is_local(source) {
                fs::canonicalize(source)?.to_string_lossy().into_owned()
            } else {
                source.to_owned()
            },
            root: target,
        };
        r.marketplaces.insert(entry.name.clone(), entry.clone());
        self.save(&r)?;
        Ok(entry)
    }
    pub fn remove_marketplace(&self, name: &str) -> Result<()> {
        let _lock = self.mutation_lock()?;
        let mut r = self.read()?;
        ensure!(
            r.marketplaces.remove(name).is_some(),
            "unknown marketplace: {name}"
        );
        self.save(&r)
    }
    pub fn update_marketplace(&self, name: &str) -> Result<Marketplace> {
        let _lock = self.mutation_lock()?;
        let mut r = self.read()?;
        let old = r
            .marketplaces
            .get(name)
            .context("unknown marketplace")?
            .clone();
        let staged = tempfile::tempdir()?;
        let root = acquire(&old.source, &staged.path().join("source"))?;
        let catalog = read_catalog(&root)?;
        ensure!(catalog.name == name, "marketplace name changed");
        let target =
            self.base()
                .join("marketplaces")
                .join(format!("{}-{}", name, uuid::Uuid::new_v4()));
        self.ensure_owned_dirs(Path::new("plugins/marketplaces"))?;
        publish_tree(&root, &target)?;
        let entry = Marketplace {
            root: target,
            ..old
        };
        r.marketplaces.insert(name.to_owned(), entry.clone());
        self.save(&r)?;
        Ok(entry)
    }
    pub fn discover(&self) -> Result<Vec<AvailablePlugin>> {
        let mut result = Vec::new();
        for m in self.list_marketplaces()? {
            for p in read_catalog(&m.root)?.plugins {
                result.push(AvailablePlugin {
                    name: p.name,
                    marketplace: m.name.clone(),
                    version: p.version,
                    description: p.description,
                    source: p.source,
                    extra: p.extra,
                });
            }
        }
        Ok(result)
    }
    pub fn list(&self) -> Result<Vec<InstalledPlugin>> {
        Ok(self
            .read()?
            .installed
            .into_iter()
            .filter(|p| self.applies(p))
            .collect())
    }
    fn applies(&self, p: &InstalledPlugin) -> bool {
        p.scope == PluginScope::User || p.project.as_deref() == Some(self.project_dir.as_path())
    }
    fn matches(p: &InstalledPlugin, spec: &str, scope: PluginScope) -> bool {
        p.scope == scope && (spec == p.name || spec == format!("{}@{}", p.name, p.marketplace))
    }
}
fn safe_name(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
        "invalid plugin/marketplace name: {s}"
    );
    Ok(())
}
fn read_json_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(v) => Ok(serde_json::from_slice(&v)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    use std::io::Write;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
fn read_catalog(root: &Path) -> Result<Catalog> {
    let catalog: Catalog =
        serde_json::from_slice(&fs::read(root.join(".claude-plugin/marketplace.json"))?)?;
    safe_name(&catalog.name)?;
    let mut names = std::collections::BTreeSet::new();
    for p in &catalog.plugins {
        safe_name(&p.name)?;
        ensure!(names.insert(&p.name), "duplicate plugin name");
    }
    Ok(catalog)
}
#[cfg(test)]
#[path = "plugin/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plugin/dependency_tests.rs"]
mod dependency_tests;
