// Purpose: Exercise offline marketplace discovery, scope isolation, concurrent installs and registry errors.
// Invariants: Read-only operations leave no files, failed updates preserve working content and ambiguous removals retain records.
// Outbound module/file tree:
// crates/jcode-base/src/plugin/tests.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/source_tests.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin/tests.rs
// ├── crates/jcode-base/src/plugin.rs
// └── crates/jcode-base/src/plugin/source_tests.rs
use super::*;

#[test]
fn public_user_loader_is_read_only_without_registry() {
    // No environment mutation or real user configuration is needed to test this contract.
    let (t, m, _) = fixture();
    assert!(m.enabled_user_roots().unwrap().is_empty());
    assert!(!t.path().join("home").exists());
}

#[test]
fn scope_precedence_disabled_mask_and_user_only() {
    let (_t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    for scope in [PluginScope::Local, PluginScope::User, PluginScope::Project] {
        m.install("demo", scope).unwrap();
    }
    assert_eq!(m.enabled_roots().unwrap()[0].scope, PluginScope::Local);
    assert_eq!(m.enabled_user_roots().unwrap()[0].scope, PluginScope::User);
    m.disable("demo", PluginScope::Local).unwrap();
    assert!(m.enabled_roots().unwrap().is_empty());
    assert_eq!(m.enabled_user_roots().unwrap().len(), 1);
    m.uninstall("demo", PluginScope::Local).unwrap();
    assert_eq!(m.enabled_roots().unwrap()[0].scope, PluginScope::Project);
    m.disable("demo", PluginScope::Project).unwrap();
    assert!(m.enabled_roots().unwrap().is_empty());
    m.uninstall("demo", PluginScope::Project).unwrap();
    assert_eq!(m.enabled_roots().unwrap()[0].scope, PluginScope::User);
}
#[test]
fn optional_manifest_and_marketplace_components() {
    let (_t, m, market) = fixture();
    fs::remove_file(market.join("demo/.claude-plugin/plugin.json")).unwrap();
    fs::write(market.join(".claude-plugin/marketplace.json"),r#"{"name":"fixture","plugins":[{"name":"demo","source":"./demo","version":"3.0.0","skills":["./skills"],"defaultEnabled":false}]}"#).unwrap();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    let p = m.install("demo", PluginScope::User).unwrap();
    assert!(!p.enabled);
    assert_eq!(p.version.as_deref(), Some("3.0.0"));
    let manifest = PluginManager::validate(&p.root).unwrap();
    assert_eq!(manifest.extra["skills"], serde_json::json!(["./skills"]));
    assert!(m.enabled_roots().unwrap().is_empty());
    m.enable("demo", PluginScope::User).unwrap();
    assert_eq!(m.enabled_roots().unwrap().len(), 1);
}
#[test]
fn malformed_duplicate_catalog_rejected() {
    let (_t, m, market) = fixture();
    fs::write(market.join(".claude-plugin/marketplace.json"),r#"{"name":"fixture","plugins":[{"name":"demo","source":"./demo"},{"name":"demo","source":"./demo"}]}"#).unwrap();
    assert!(m.add_marketplace(market.to_str().unwrap()).is_err());
    assert!(m.list_marketplaces().unwrap().is_empty());
}
#[test]
fn failed_add_can_retry_and_remove_can_readd() {
    let (_t, m, market) = fixture();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("absent", market.join("bad-link")).unwrap();
        assert!(m.add_marketplace(market.to_str().unwrap()).is_err());
        fs::remove_file(market.join("bad-link")).unwrap();
    }
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    m.remove_marketplace("fixture").unwrap();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    assert_eq!(m.list_marketplaces().unwrap().len(), 1);
}
#[test]
fn parallel_project_installs_do_not_lose_updates() {
    let (t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let manager =
                PluginManager::new(t.path().join("home"), t.path().join(format!("project-{n}")));
            std::thread::spawn(move || manager.install("demo", PluginScope::Project).unwrap())
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(m.read().unwrap().installed.len(), 8);
}
#[cfg(unix)]
#[test]
fn owned_cache_symlink_redirect_rejected() {
    let (t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    let outside = t.path().join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, m.base().join("cache")).unwrap();
    assert!(m.install("demo", PluginScope::User).is_err());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}
#[test]
fn component_path_escape_and_dependencies_explicitly_rejected() {
    let (_t, m, market) = fixture();
    fs::write(market.join(".claude-plugin/marketplace.json"),r#"{"name":"fixture","plugins":[{"name":"demo","source":"./demo","agents":["../private"]}]}"#).unwrap();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    assert!(m.install("demo", PluginScope::User).is_err());
    fs::write(market.join(".claude-plugin/marketplace.json"),r#"{"name":"fixture","plugins":[{"name":"demo","source":"./demo","dependencies":["other@fixture"]}]}"#).unwrap();
    m.update_marketplace("fixture").unwrap();
    assert!(
        m.install("demo", PluginScope::User)
            .unwrap_err()
            .to_string()
            .contains("dependency")
    );
}
#[test]
fn uninstall_ambiguous_registry_preserves_all_records() {
    let (_t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    m.install("demo", PluginScope::User).unwrap();
    let mut registry = m.read().unwrap();
    let mut other = registry.installed[0].clone();
    other.marketplace = "second".into();
    registry.installed.push(other);
    m.save(&registry).unwrap();
    assert!(m.uninstall("demo", PluginScope::User).is_err());
    assert_eq!(m.list().unwrap().len(), 2);
    assert!(m.enabled_roots().unwrap().is_empty());
    m.uninstall("demo@second", PluginScope::User).unwrap();
    assert_eq!(m.list().unwrap().len(), 1);
}
fn fixture() -> (tempfile::TempDir, PluginManager, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let project = t.path().join("project");
    fs::create_dir(&project).unwrap();
    let market = t.path().join("market");
    fs::create_dir_all(market.join(".claude-plugin")).unwrap();
    fs::create_dir_all(market.join("demo/.claude-plugin")).unwrap();
    fs::write(
        market.join(".claude-plugin/marketplace.json"),
        r#"{"name":"fixture","plugins":[{"name":"demo","source":"./demo"}]}"#,
    )
    .unwrap();
    fs::write(
        market.join("demo/.claude-plugin/plugin.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::create_dir(market.join("demo/skills")).unwrap();
    fs::write(market.join("demo/skills/hello.md"), "hello").unwrap();
    let manager = PluginManager::new(t.path().join("home"), project);
    (t, manager, market)
}
#[test]
fn offline_lifecycle_and_generation() {
    let (_t, m, market) = fixture();
    let before = generation();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    assert_eq!(m.discover().unwrap()[0].name, "demo");
    let p = m.install("demo@fixture", PluginScope::User).unwrap();
    assert_eq!(p.version.as_deref(), Some("1.0.0"));
    assert!(p.root.join("skills/hello.md").exists());
    assert!(generation() > before);
    assert_eq!(m.enabled_roots().unwrap().len(), 1);
    m.disable("demo", PluginScope::User).unwrap();
    assert!(m.enabled_roots().unwrap().is_empty());
    m.enable("demo", PluginScope::User).unwrap();
    assert_eq!(m.enabled_roots().unwrap().len(), 1);
    fs::write(
        market.join("demo/.claude-plugin/plugin.json"),
        r#"{"name":"demo","version":"2.0.0"}"#,
    )
    .unwrap();
    m.update_marketplace("fixture").unwrap();
    let p = m.update("demo", PluginScope::User).unwrap();
    assert_eq!(p.version.as_deref(), Some("2.0.0"));
    m.uninstall("demo", PluginScope::User).unwrap();
    assert!(m.list().unwrap().is_empty());
    m.remove_marketplace("fixture").unwrap();
    assert!(m.list_marketplaces().unwrap().is_empty());
}
#[test]
fn read_only_discovery_creates_nothing() {
    let (t, m, _) = fixture();
    assert!(m.list().unwrap().is_empty());
    assert!(m.discover().unwrap().is_empty());
    assert!(m.enabled_roots().unwrap().is_empty());
    assert!(!t.path().join("home").exists());
}
#[test]
fn scope_isolation() {
    let (t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    for scope in [PluginScope::User, PluginScope::Project, PluginScope::Local] {
        m.install("demo", scope).unwrap();
    }
    assert_eq!(m.list().unwrap().len(), 3);
    let other = PluginManager::new(t.path().join("home"), t.path().join("other"));
    assert_eq!(other.list().unwrap().len(), 1);
    m.disable("demo", PluginScope::Project).unwrap();
    assert_eq!(m.list().unwrap().iter().filter(|p| p.enabled).count(), 2);
}
#[test]
fn update_failure_preserves_working_plugin() {
    let (_t, m, market) = fixture();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    let p = m.install("demo", PluginScope::User).unwrap();
    fs::write(market.join("demo/.claude-plugin/plugin.json"), "invalid").unwrap();
    m.update_marketplace("fixture").unwrap();
    assert!(m.update("demo", PluginScope::User).is_err());
    assert_eq!(m.list().unwrap()[0].root, p.root);
    assert_eq!(m.enabled_roots().unwrap().len(), 1);
}
#[test]
fn traversal_rejected() {
    let (_t, m, market) = fixture();
    fs::write(
        market.join(".claude-plugin/marketplace.json"),
        r#"{"name":"fixture","plugins":[{"name":"demo","source":"../escape"}]}"#,
    )
    .unwrap();
    m.add_marketplace(market.to_str().unwrap()).unwrap();
    assert!(m.install("demo", PluginScope::User).is_err());
    assert!(m.list().unwrap().is_empty());
    assert!(safe_name("../oops").is_err());
    assert!(safe_name("--config").is_ok());
}
#[cfg(unix)]
#[test]
fn symlink_content_rejected() {
    let (t, m, market) = fixture();
    fs::write(t.path().join("secret"), "private").unwrap();
    std::os::unix::fs::symlink(t.path().join("secret"), market.join("demo/leak")).unwrap();
    assert!(m.add_marketplace(market.to_str().unwrap()).is_err());
    assert!(m.list_marketplaces().unwrap().is_empty());
}
#[test]
fn corrupt_registry_fails_closed() {
    let (_t, m, _) = fixture();
    fs::create_dir_all(m.base()).unwrap();
    fs::write(m.base().join("registry.json"), "broken").unwrap();
    assert!(m.list().is_err());
}

#[path = "source_tests.rs"]
mod sources;
