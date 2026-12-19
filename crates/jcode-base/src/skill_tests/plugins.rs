// Purpose: Construct installed manifests and alternative directory layouts to verify plugin skill discovery.
// Invariants: Honor disabled installations, avoid marketplace catalog entries and enforce the scan depth limit.
// Outbound module/file tree:
// crates/jcode-base/src/skill_tests/plugins.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn write_installed_plugins_manifest(plugins_root: &Path, install_paths: &[&Path]) {
    let plugins: serde_json::Map<String, serde_json::Value> = install_paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            (
                format!("plugin-{i}@test-marketplace"),
                serde_json::json!([{ "scope": "user", "installPath": path, "version": "1.0.0" }]),
            )
        })
        .collect();
    std::fs::write(
        plugins_root.join("installed_plugins.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 2,
            "plugins": plugins,
        }))
        .expect("serialize manifest"),
    )
    .expect("write manifest");
}

#[test]
fn plugin_skills_load_from_installed_plugins_manifest() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path();

    // Mirror the real Claude Code layout:
    // cache/<marketplace>/<plugin>/<version>/skills/<skill>/SKILL.md
    let install = plugins_root.join("cache/test-marketplace/vercel/0.40.1");
    write_plugin_skill(&install, "ai-gateway");
    // Nested skill trees (templates a plugin installs into projects) are
    // not the plugin's own skills; Claude Code loads only `<root>/skills`.
    write_plugin_skill(&install.join(".claude"), "benchmark-agents");
    write_plugin_skill(&install.join("template"), "template-skill");
    write_installed_plugins_manifest(plugins_root, &[&install]);

    let mut registry = SkillRegistry::default();
    let count = registry.load_plugin_skills_from_root(plugins_root);

    assert_eq!(count, 1);
    assert!(
        registry.get("vercel:ai-gateway").is_some(),
        "namespaced like Claude Code"
    );
    assert!(registry.contains("ai-gateway"), "bare name still resolves");
    assert!(!registry.contains("benchmark-agents"));
    // Reloading (by either name) keeps the plugin namespace.
    assert!(registry.reload("ai-gateway").expect("reload"));
    assert!(registry.get("vercel:ai-gateway").is_some());
    assert_eq!(registry.list().len(), 1, "no un-namespaced duplicate");
    assert!(!registry.contains("template-skill"));
}

#[test]
fn plugin_disabled_in_claude_settings_loads_no_skills() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let settings = temp.path().join("external/.claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"enabledPlugins":{"off@enabled-test":false,"on@enabled-test":true}}"#,
    )
    .unwrap();
    let plugins_root = temp.path().join("plugins");
    let off = plugins_root.join("cache/test-marketplace/off/1.0.0");
    let on = plugins_root.join("cache/test-marketplace/on/1.0.0");
    write_plugin_skill(&off, "off-skill");
    write_plugin_skill(&on, "on-skill");
    // Own manifest keys: other plugin tests share `plugin-N@test-marketplace`
    // and run without the env lock, so these settings must not touch them.
    std::fs::create_dir_all(&plugins_root).unwrap();
    std::fs::write(
        plugins_root.join("installed_plugins.json"),
        serde_json::json!({"version": 2, "plugins": {
            "off@enabled-test": [{"installPath": off}],
            "on@enabled-test": [{"installPath": on}],
        }})
        .to_string(),
    )
    .unwrap();

    let mut registry = SkillRegistry::default();
    registry.load_plugin_skills_from_root(&plugins_root);
    // Every plugin off: the cache must not be scanned as a fallback.
    std::fs::write(
        &settings,
        r#"{"enabledPlugins":{"off@enabled-test":false,"on@enabled-test":false}}"#,
    )
    .unwrap();
    let mut all_off = SkillRegistry::default();
    all_off.load_plugin_skills_from_root(&plugins_root);
    match previous {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }

    assert!(
        !registry.contains("off-skill"),
        "enabledPlugins false turns it off"
    );
    assert!(registry.get("on:on-skill").is_some());
    assert!(
        all_off.list().is_empty(),
        "all plugins off loads no plugin skills"
    );
}

#[test]
fn plugin_skills_fall_back_to_cache_scan_without_manifest() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path();

    let install = plugins_root.join("cache/test-marketplace/my-plugin/1.0.0");
    write_plugin_skill(&install, "cache-skill");

    let mut registry = SkillRegistry::default();
    let count = registry.load_plugin_skills_from_root(plugins_root);

    assert_eq!(count, 1);
    assert!(registry.contains("cache-skill"));
}

#[test]
fn plugin_skills_load_from_repos_layout() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path();

    let repo = plugins_root.join("repos/owner/my-plugin");
    write_plugin_skill(&repo, "repo-skill");

    let mut registry = SkillRegistry::default();
    let count = registry.load_plugin_skills_from_root(plugins_root);

    assert_eq!(count, 1);
    assert!(registry.contains("repo-skill"));
}

#[test]
fn plugin_scan_skips_marketplace_catalog_when_manifest_exists() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path();

    // Installed plugin listed in the manifest.
    let install = plugins_root.join("cache/test-marketplace/installed/1.0.0");
    write_plugin_skill(&install, "installed-skill");
    write_installed_plugins_manifest(plugins_root, &[&install]);

    // Marketplace catalog entry the user never installed.
    write_plugin_skill(
        &plugins_root.join("marketplaces/test-marketplace/plugins/uninstalled"),
        "uninstalled-skill",
    );
    // Cache entry not referenced by the manifest (stale install).
    write_plugin_skill(
        &plugins_root.join("cache/test-marketplace/stale/0.1.0"),
        "stale-skill",
    );

    let mut registry = SkillRegistry::default();
    registry.load_plugin_skills_from_root(plugins_root);

    assert!(registry.contains("installed-skill"));
    assert!(
        !registry.contains("uninstalled-skill"),
        "marketplace catalog skills must not load"
    );
    assert!(
        !registry.contains("stale-skill"),
        "cache entries outside the manifest must not load when a manifest exists"
    );
}

#[test]
fn plugin_scan_respects_depth_bound() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path();

    // Deeper than PLUGIN_SCAN_MAX_DEPTH below the cache root.
    let too_deep = plugins_root.join("cache/a/b/c/d/e/f");
    write_plugin_skill(&too_deep, "too-deep-skill");

    let mut registry = SkillRegistry::default();
    let count = registry.load_plugin_skills_from_root(plugins_root);

    assert_eq!(count, 0);
    assert!(!registry.contains("too-deep-skill"));
}

#[test]
fn explicit_jcode_skill_wins_over_plugin_skill_with_same_name() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plugins_root = temp.path().join("plugins");

    let install = plugins_root.join("cache/test-marketplace/my-plugin/1.0.0");
    write_plugin_skill_with_description(&install, "shared-name", "plugin version");

    // Explicit jcode skill with the same name.
    write_test_skill(temp.path(), ".jcode", "shared-name");

    // Mirror load ordering: plugins first, then explicit skill dirs, so
    // the later (explicit) insert wins in the registry map.
    let mut registry = SkillRegistry::default();
    registry.load_plugin_skills_from_root(&plugins_root);
    registry
        .load_from_dir(&temp.path().join(".jcode/skills"))
        .expect("load explicit skills");

    let skill = registry.get("shared-name").expect("skill present");
    assert_eq!(
        skill.description, "Test skill shared-name",
        "explicit jcode skill must override the plugin-provided one"
    );
}

#[test]
fn plugin_skill_dirs_empty_for_missing_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let missing = temp.path().join("does-not-exist");
    assert!(SkillRegistry::plugin_skill_dirs_under(&missing).is_empty());
}
