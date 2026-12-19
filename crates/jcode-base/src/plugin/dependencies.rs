// Purpose: Parse dependency identifiers, merge effective manifests and check the installed graph without acquisition.
// Invariants: Bound dependency depth and size, validate component paths and reject cycles or missing and disabled dependencies.
// Outbound module/file tree:
// crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/plugin/source.rs
// ├── crates/jcode-base/src/plugin_components.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/activation_tests.rs
// ├── crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/plugin/dependency_name_tests.rs
// ├── crates/jcode-base/src/plugin/dependency_tests.rs
// ├── crates/jcode-base/src/plugin/source_tests.rs
// └── crates/jcode-base/src/plugin/tests.rs
//! Dependency acquisition is atomic at the registry boundary. Missing or untrusted
//! manifest-only edges fail closed, deliberately stricter than Claude's warning path.
use super::*;
use std::collections::{BTreeSet, HashSet};

const MAX_NODES: usize = 256;
const MAX_DEPTH: usize = 64;

pub(super) fn parse(value: Option<&serde_json::Value>) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .context("plugin dependencies must be an array")?;
    ensure!(
        array.len() <= MAX_NODES,
        "plugin dependency list exceeds 256 entries"
    );
    let mut result = BTreeSet::new();
    for value in array {
        let id = if let Some(id) = value.as_str() {
            ensure!(
                !id.contains("@^"),
                "unsupported dependency version range: {id}"
            );
            id.to_owned()
        } else if let Some(object) = value.as_object() {
            ensure!(
                object
                    .keys()
                    .all(|k| matches!(k.as_str(), "name" | "marketplace")),
                "unsupported dependency object options; expected name and optional marketplace"
            );
            let name = object
                .get("name")
                .and_then(|v| v.as_str())
                .context("dependency object requires string name")?;
            ensure!(
                valid_identifier(name),
                "invalid dependency object name: {name}"
            );
            match object.get("marketplace") {
                Some(marketplace) => {
                    let marketplace = marketplace
                        .as_str()
                        .context("dependency marketplace must be a string")?;
                    ensure!(
                        valid_identifier(marketplace),
                        "invalid dependency marketplace: {marketplace}"
                    );
                    format!("{name}@{marketplace}")
                }
                None => name.to_owned(),
            }
        } else {
            bail!(
                "unsupported dependency declaration; expected identifier or name/marketplace object"
            )
        };
        let parts: Vec<_> = id.split('@').collect();
        ensure!(
            (1..=2).contains(&parts.len()) && parts.iter().all(|part| valid_identifier(part)),
            "invalid dependency identifier: {id}"
        );
        result.insert(id);
    }
    Ok(result.into_iter().collect())
}

fn valid_identifier(value: &str) -> bool {
    safe_name(value).is_ok()
}

fn qualified(id: &str, declaring_marketplace: &str) -> String {
    if id.contains('@') {
        id.to_owned()
    } else {
        format!("{id}@{declaring_marketplace}")
    }
}

fn root_allowlist(catalog: &Catalog) -> Result<HashSet<String>> {
    let Some(value) = &catalog.allow_cross_marketplace_dependencies_on else {
        return Ok(HashSet::new());
    };
    let values = value
        .as_array()
        .context("allowCrossMarketplaceDependenciesOn must be an array of marketplace names")?;
    ensure!(
        values.len() <= MAX_NODES,
        "dependency marketplace allowlist exceeds 256 entries"
    );
    values
        .iter()
        .map(|value| {
            let name = value
                .as_str()
                .context("dependency marketplace allowlist entries must be strings")?;
            safe_name(name)?;
            Ok(name.to_owned())
        })
        .collect()
}

#[path = "dependencies/transaction.rs"]
mod transaction;

impl PluginManager {
    pub fn validate(path: &Path) -> Result<PluginManifest> {
        let component_root = if path.is_file() {
            let parent = path.parent().context("manifest has no parent")?;
            if parent.file_name().is_some_and(|n| n == ".claude-plugin") {
                parent.parent().unwrap_or(parent).to_path_buf()
            } else {
                parent.to_path_buf()
            }
        } else {
            path.to_path_buf()
        };
        let path = if path.is_file() {
            path.to_path_buf()
        } else {
            path.join(".claude-plugin/plugin.json")
        };
        let manifest: PluginManifest = serde_json::from_slice(
            &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
        )?;
        safe_name(&manifest.name)?;
        for key in [
            "commands",
            "skills",
            "agents",
            "hooks",
            "mcpServers",
            "lspServers",
            "outputStyles",
        ] {
            if let Some(value) = manifest.extra.get(key) {
                if key == "commands" && value.is_object() {
                    crate::plugin_components::validate_command_map(&component_root, value)?;
                } else {
                    validate_component_paths(&component_root, value)?;
                }
            }
        }
        parse(manifest.extra.get("dependencies"))?;
        Ok(manifest)
    }
    /// Read-only diagnostics for enabled records whose effective dependency graph
    /// cannot load. This never acquires sources or changes enablement.
    pub fn dependency_diagnostics(&self) -> Result<Vec<String>> {
        let records = effective_records(self.list()?);
        Ok(satisfied(&records, &self.base().join("cache")).1)
    }
}

fn effective_manifest(
    source: &Path,
    name: &str,
    version: Option<String>,
    description: Option<String>,
    extra: &BTreeMap<String, serde_json::Value>,
) -> Result<PluginManifest> {
    let path = source.join(".claude-plugin/plugin.json");
    let mut manifest = if path.exists() {
        PluginManager::validate(source)?
    } else {
        PluginManifest {
            name: name.to_owned(),
            version: version.clone(),
            description: description.clone(),
            extra: BTreeMap::new(),
        }
    };
    ensure!(
        manifest.name == name,
        "plugin manifest name does not match marketplace"
    );
    manifest.version = manifest.version.or(version);
    manifest.description = manifest.description.or(description);
    for (key, value) in extra {
        match key.as_str() {
            "strict" | "defaultEnabled" | "category" | "tags" => continue,
            "dependencies" => {
                parse(Some(value))?;
            }
            _ => {}
        }
        if let Some(existing) = manifest.extra.get_mut(key) {
            if existing == value {
                continue;
            }
            if let (Some(left), Some(right)) = (existing.as_array_mut(), value.as_array()) {
                left.extend(right.iter().cloned());
            } else {
                bail!("conflicting marketplace and manifest field: {key}");
            }
        } else {
            manifest.extra.insert(key.clone(), value.clone());
        }
    }
    for key in [
        "commands",
        "skills",
        "agents",
        "hooks",
        "mcpServers",
        "lspServers",
        "outputStyles",
    ] {
        if let Some(value) = manifest.extra.get(key) {
            if key == "commands" && value.is_object() {
                crate::plugin_components::validate_command_map(source, value)?;
            } else {
                validate_component_paths(source, value)?;
            }
        }
    }
    Ok(manifest)
}
fn validate_component_paths(root: &Path, value: &serde_json::Value) -> Result<()> {
    match value {
        serde_json::Value::String(path) => {
            let path = path.strip_prefix("${CLAUDE_PLUGIN_ROOT}/").unwrap_or(path);
            contained(root, path)?;
        }
        serde_json::Value::Array(paths) => {
            for path in paths {
                validate_component_paths(root, path)?;
            }
        }
        // Inline hook/MCP/LSP configuration contains commands, not component paths.
        serde_json::Value::Object(_) => {}
        _ => bail!("invalid component path declaration"),
    }
    Ok(())
}
fn installed_dependencies(record: &InstalledPlugin, base: &Path) -> Result<Vec<String>> {
    let base = base.canonicalize()?;
    let root = record.root.canonicalize()?;
    ensure!(
        root.starts_with(base),
        "dependency {}@{} escapes managed cache",
        record.name,
        record.marketplace
    );
    let manifest = PluginManager::validate(&root)?;
    ensure!(
        manifest.name == record.name,
        "dependency {}@{} manifest identity mismatch",
        record.name,
        record.marketplace
    );
    parse(manifest.extra.get("dependencies"))
}

pub(super) fn effective_records(
    records: Vec<InstalledPlugin>,
) -> BTreeMap<(String, String), InstalledPlugin> {
    let rank = |scope| match scope {
        PluginScope::User => 0,
        PluginScope::Project => 1,
        PluginScope::Local => 2,
    };
    let mut chosen: BTreeMap<(String, String), InstalledPlugin> = BTreeMap::new();
    for record in records {
        let key = (record.name.clone(), record.marketplace.clone());
        if chosen
            .get(&key)
            .is_none_or(|old| rank(record.scope) > rank(old.scope))
        {
            chosen.insert(key, record);
        }
    }
    chosen
}

pub(super) fn satisfied(
    records: &BTreeMap<(String, String), InstalledPlugin>,
    base: &Path,
) -> (HashSet<(String, String)>, Vec<String>) {
    fn check(
        key: &(String, String),
        records: &BTreeMap<(String, String), InstalledPlugin>,
        base: &Path,
        visiting: &mut Vec<(String, String)>,
        done: &mut BTreeMap<(String, String), std::result::Result<(), String>>,
    ) -> std::result::Result<(), String> {
        if let Some(result) = done.get(key) {
            return result.clone();
        }
        let id = format!("{}@{}", key.0, key.1);
        if visiting.contains(key) {
            return Err(format!("dependency cycle at {id}"));
        }
        if visiting.len() >= MAX_DEPTH || done.len() + visiting.len() >= MAX_NODES {
            return Err("dependency graph exceeds runtime size/depth limit".to_owned());
        }
        let record = records
            .get(key)
            .ok_or_else(|| format!("dependency {id} is not installed"))?;
        if !record.enabled {
            return Err(format!(
                "dependency {id} is disabled; enable dependency first"
            ));
        }
        if records.values().filter(|p| p.name == key.0).count() != 1 {
            return Err(format!(
                "dependency {id} has conflicting marketplace records"
            ));
        }
        let result = installed_dependencies(record, base)
            .map_err(|error| format!("dependency {id} is invalid: {error}"));
        let result = match result {
            Err(error) => Err(error),
            Ok(deps) => {
                visiting.push(key.clone());
                let result = deps.iter().try_for_each(|dependency| {
                    let dependency = qualified(dependency, &key.1);
                    let (name, market) =
                        dependency.split_once('@').ok_or("unqualified dependency")?;
                    check(
                        &(name.to_owned(), market.to_owned()),
                        records,
                        base,
                        visiting,
                        done,
                    )
                });
                visiting.pop();
                result
            }
        };
        done.insert(key.clone(), result.clone());
        result
    }
    let mut allowed = HashSet::new();
    let mut diagnostics = Vec::new();
    for (key, record) in records {
        if !record.enabled {
            continue;
        }
        let mut done = BTreeMap::new();
        match check(key, records, base, &mut Vec::new(), &mut done) {
            Ok(()) => {
                allowed.insert(key.clone());
            }
            Err(error) => diagnostics.push(format!("plugin {}@{} inactive: {error}", key.0, key.1)),
        }
    }
    (allowed, diagnostics)
}
