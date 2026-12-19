// Purpose: Stage the requested graph, publish validated payloads and commit the registry under the mutation lock.
// Invariants: Require the root marketplace allowlist for cross-market dependencies, preserve explicit disables and clean failed publications.
// Outbound module/file tree:
// crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/source.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin/dependencies/transaction.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// └── crates/jcode-base/src/plugin/dependencies.rs
use super::*;

struct Staged {
    id: String,
    source: PathBuf,
    record: InstalledPlugin,
}

struct Walk<'a> {
    manager: &'a PluginManager,
    registry: &'a Registry,
    stage: &'a Path,
    scope: PluginScope,
    root_marketplace: String,
    root_active: bool,
    root_automatically_disabled: bool,
    allowlist: HashSet<String>,
    visiting: Vec<String>,
    visited: HashSet<String>,
    staged: Vec<Staged>,
}

impl Walk<'_> {
    fn visit(&mut self, id: &str, root: bool) -> Result<()> {
        if let Some(start) = self.visiting.iter().position(|v| v == id) {
            let mut chain = self.visiting[start..].to_vec();
            chain.push(id.to_owned());
            bail!("dependency cycle: {}", chain.join(" -> "));
        }
        if self.visited.contains(id) {
            return Ok(());
        }
        ensure!(
            self.visiting.len() < MAX_DEPTH,
            "dependency graph exceeds depth 64"
        );
        ensure!(
            self.visited.len() + self.visiting.len() < MAX_NODES,
            "dependency graph exceeds 256 nodes"
        );
        let (name, market) = id
            .split_once('@')
            .context("dependency must have a marketplace")?;
        safe_name(name)?;
        safe_name(market)?;
        let rank = |scope| match scope {
            PluginScope::User => 0,
            PluginScope::Project => 1,
            PluginScope::Local => 2,
        };
        if !root {
            if let Some(effective) = self
                .registry
                .installed
                .iter()
                .filter(|p| {
                    self.manager.applies(p)
                        && rank(p.scope) <= rank(self.scope)
                        && p.name == name
                        && p.marketplace == market
                })
                .max_by_key(|p| rank(p.scope))
            {
                ensure!(
                    effective.enabled || effective.automatically_disabled,
                    "dependency {id} is disabled or masked by {} scope; enable dependency first (automatic override of explicit disabled policy is unsupported)",
                    effective.scope
                );
            }
            let existing: Vec<_> = self
                .registry
                .installed
                .iter()
                .filter(|p| {
                    self.manager.applies(p)
                        && p.scope == self.scope
                        && p.name == name
                        && p.marketplace == market
                })
                .collect();
            ensure!(existing.len() <= 1, "ambiguous installed dependency: {id}");
            if let Some(existing) = existing.first().filter(|p| {
                p.enabled || market == self.root_marketplace || self.allowlist.contains(market)
            }) {
                ensure!(
                    existing.enabled || existing.automatically_disabled,
                    "dependency {id} is disabled; enable dependency first (automatic override of explicit disabled policy is unsupported)"
                );
                // Reuse installed bytes and dependency edges, not newer catalog bytes.
                let deps = installed_dependencies(existing, &self.manager.base().join("cache"))?;
                self.visiting.push(id.to_owned());
                for dependency in deps {
                    self.visit(&qualified(&dependency, market), false)?;
                }
                self.visiting.pop();
                self.visited.insert(id.to_owned());
                return Ok(());
            }
            ensure!(
                market == self.root_marketplace || self.allowlist.contains(market),
                "dependency {id} crosses marketplaces and is not in ROOT marketplace allowCrossMarketplaceDependenciesOn; install and enable dependency first"
            );
        }
        ensure!(
            !self.registry.installed.iter().any(|p| {
                self.manager.applies(p)
                    && rank(p.scope) <= rank(self.scope)
                    && p.name == name
                    && p.marketplace != market
            }),
            "another marketplace already supplies this visible plugin name: {name}"
        );
        ensure!(
            !self
                .staged
                .iter()
                .any(|p| p.record.name == name && p.record.marketplace != market),
            "dependency graph supplies conflicting marketplaces for plugin name: {name}"
        );
        let marketplace =
            self.registry.marketplaces.get(market).with_context(|| {
                format!("dependency {id} not found: marketplace is not configured")
            })?;
        let catalog = read_catalog(&marketplace.root)?;
        let plugin = catalog
            .plugins
            .into_iter()
            .find(|p| p.name == name)
            .with_context(|| format!("dependency {id} not found in marketplace"))?;
        let slot = self.stage.join(format!("node-{}", self.staged.len()));
        fs::create_dir(&slot)?;
        let acquired = plugin_source(&marketplace.root, &plugin.source, &slot.join("checkout"))?;
        let manifest = effective_manifest(
            &acquired,
            name,
            plugin.version.clone(),
            plugin.description,
            &plugin.extra,
        )?;
        ensure!(
            manifest.name == name,
            "plugin manifest name does not match marketplace"
        );
        let deps = parse(manifest.extra.get("dependencies"))?;
        let default_enabled = plugin
            .extra
            .get("defaultEnabled")
            .or_else(|| manifest.extra.get("defaultEnabled"));
        if let Some(value) = default_enabled {
            ensure!(value.is_boolean(), "defaultEnabled must be a boolean");
        }
        if root
            && !self.registry.installed.iter().any(|p| {
                self.manager.applies(p)
                    && p.scope == self.scope
                    && p.name == name
                    && p.marketplace == market
            })
        {
            self.root_active = default_enabled.and_then(|v| v.as_bool()).unwrap_or(true);
        }
        // Copy every payload before publishing any registry-visible location.
        let payload = slot.join("payload");
        copy_tree(&acquired, &payload)?;
        atomic_json(&payload.join(".claude-plugin/plugin.json"), &manifest)?;
        let record = InstalledPlugin {
            name: name.to_owned(),
            marketplace: market.to_owned(),
            version: manifest.version.clone().or(plugin.version),
            root: self
                .manager
                .base()
                .join("cache")
                .join(market)
                .join(name)
                .join(uuid::Uuid::new_v4().to_string()),
            scope: self.scope,
            enabled: self.root_active,
            automatically_disabled: if root {
                self.root_automatically_disabled
            } else {
                !self.root_active
            },
            project: if self.scope == PluginScope::User {
                None
            } else {
                Some(self.manager.project_dir.clone())
            },
        };
        self.staged.push(Staged {
            id: id.to_owned(),
            source: payload,
            record,
        });
        self.visiting.push(id.to_owned());
        for dependency in deps {
            self.visit(&qualified(&dependency, market), false)?;
        }
        self.visiting.pop();
        self.visited.insert(id.to_owned());
        Ok(())
    }
}

impl PluginManager {
    pub(in crate::plugin) fn enable_dependency_closure(
        &self,
        registry: &mut Registry,
        root: &InstalledPlugin,
    ) -> Result<()> {
        let base = self.base().join("cache");
        let rank = |scope| match scope {
            PluginScope::User => 0,
            PluginScope::Project => 1,
            PluginScope::Local => 2,
        };
        let mut pending = vec![(root.name.clone(), root.marketplace.clone())];
        let mut seen = HashSet::new();
        while let Some((name, market)) = pending.pop() {
            if !seen.insert((name.clone(), market.clone())) {
                continue;
            }
            ensure!(
                seen.len() <= MAX_NODES,
                "dependency graph exceeds 256 nodes"
            );
            let record = registry
                .installed
                .iter_mut()
                .filter(|p| {
                    self.applies(p)
                        && rank(p.scope) <= rank(root.scope)
                        && p.name == name
                        && p.marketplace == market
                })
                .max_by_key(|p| rank(p.scope))
                .with_context(|| {
                    format!(
                        "dependency {name}@{market} is not installed in a scope visible to {}",
                        root.scope
                    )
                })?;
            if record.automatically_disabled && record.scope == root.scope {
                record.enabled = true;
                record.automatically_disabled = false;
            }
            ensure!(
                record.enabled,
                "dependency {name}@{market} is disabled; enable dependency first"
            );
            for dependency in installed_dependencies(record, &base)? {
                let dependency = qualified(&dependency, &market);
                let (name, market) = dependency
                    .split_once('@')
                    .context("unqualified dependency")?;
                pending.push((name.to_owned(), market.to_owned()));
            }
        }
        let visible = effective_records(
            registry
                .installed
                .iter()
                .filter(|p| self.applies(p) && rank(p.scope) <= rank(root.scope))
                .cloned()
                .collect(),
        );
        let (allowed, diagnostics) = satisfied(&visible, &base);
        ensure!(
            allowed.contains(&(root.name.clone(), root.marketplace.clone())),
            "required dependency closure cannot activate: {}",
            diagnostics.join("; ")
        );
        Ok(())
    }

    pub(in crate::plugin) fn dependency_transaction(
        &self,
        spec: &str,
        scope: PluginScope,
        update: bool,
    ) -> Result<InstalledPlugin> {
        let _lock = self.mutation_lock()?;
        let mut registry = self.read()?;
        let old = if update {
            let matches: Vec<_> = registry
                .installed
                .iter()
                .filter(|p| self.applies(p) && Self::matches(p, spec, scope))
                .cloned()
                .collect();
            ensure!(
                matches.len() == 1,
                "plugin not installed or ambiguous: {spec}"
            );
            Some(matches[0].clone())
        } else {
            None
        };
        let id = if let Some(old) = &old {
            format!("{}@{}", old.name, old.marketplace)
        } else {
            let mut matches = Vec::new();
            for market in registry.marketplaces.values() {
                for plugin in read_catalog(&market.root)?.plugins {
                    let id = format!("{}@{}", plugin.name, market.name);
                    if spec == plugin.name || spec == id {
                        matches.push(id);
                    }
                }
            }
            ensure!(matches.len() == 1, "plugin not found or ambiguous: {spec}");
            let id = matches.remove(0);
            ensure!(
                !registry
                    .installed
                    .iter()
                    .any(|p| self.applies(p) && Self::matches(p, &id, scope)),
                "plugin already installed"
            );
            id
        };
        let (_, root_marketplace) = id.split_once('@').context("invalid plugin identity")?;
        let root_catalog = read_catalog(
            &registry
                .marketplaces
                .get(root_marketplace)
                .context("marketplace removed")?
                .root,
        )?;
        let stage = tempfile::tempdir()?;
        let mut walk = Walk {
            manager: self,
            registry: &registry,
            stage: stage.path(),
            scope,
            root_marketplace: root_marketplace.to_owned(),
            root_active: old.as_ref().is_none_or(|p| p.enabled),
            root_automatically_disabled: old.as_ref().is_some_and(|p| p.automatically_disabled),
            allowlist: root_allowlist(&root_catalog)?,
            visiting: Vec::new(),
            visited: HashSet::new(),
            staged: Vec::new(),
        };
        walk.visit(&id, true)?;
        let staged = walk.staged;
        let root = staged
            .iter()
            .find(|p| p.id == id)
            .context("root plugin was not staged")?
            .record
            .clone();
        let mut published = Vec::new();
        let result = (|| -> Result<()> {
            for plugin in staged {
                self.ensure_owned_dirs(
                    &Path::new("plugins/cache")
                        .join(&plugin.record.marketplace)
                        .join(&plugin.record.name),
                )?;
                publish_tree(&plugin.source, &plugin.record.root)?;
                published.push(plugin.record.root.clone());
                if plugin.id == id && update {
                    let index = registry
                        .installed
                        .iter()
                        .position(|p| self.applies(p) && Self::matches(p, &id, scope))
                        .context("installed root disappeared")?;
                    registry.installed[index] = plugin.record;
                } else {
                    registry.installed.push(plugin.record);
                }
            }
            if root.enabled {
                self.enable_dependency_closure(&mut registry, &root)?;
            }
            self.save(&registry)
        })();
        if let Err(mut error) = result {
            for path in published {
                if let Err(cleanup) = fs::remove_dir_all(&path) {
                    error = error.context(format!(
                        "could not remove abandoned plugin payload {}: {cleanup}",
                        path.display()
                    ));
                }
            }
            return Err(error);
        }
        Ok(root)
    }
}
