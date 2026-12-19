// Purpose: Check namespaced profiles across install, disable, enable and uninstall in separate workspaces.
// Invariants: Keep profiles local to the enabled project and reject traversal through plugin names.
// Outbound module/file tree:
// crates/jcode-base/src/agent_profile_plugin_tests.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/plugin.rs
// └── crates/jcode-base/src/plugin_components_tests_fixture.rs
use super::*;
use crate::plugin::PluginScope;
use crate::plugin_components::fixture::Fixture;

#[test]
fn plugin_profiles_list_load_scope_disable_and_uninstall() {
    let f = Fixture::new();
    f.manager
        .install("registry-fixture", PluginScope::Local)
        .unwrap();
    let names = list(&f.project).unwrap();
    assert!(names.contains(&"registry-fixture:reviewer".to_owned()));
    assert!(names.contains(&"registry-fixture:custom".to_owned()));
    assert!(
        !list(&f.other)
            .unwrap()
            .contains(&"registry-fixture:reviewer".to_owned())
    );
    let (profile, fields) = load_with_metadata("registry-fixture:reviewer", &f.project).unwrap();
    assert_eq!(profile.name, "registry-fixture:reviewer");
    assert_eq!(profile.instructions.trim(), "Review carefully.");
    assert_eq!(fields, ["model"]);
    assert!(profile.instruction_sources.is_empty());
    assert!(load("registry-fixture:../reviewer", &f.project).is_err());
    f.manager
        .disable("registry-fixture", PluginScope::Local)
        .unwrap();
    assert!(!list(&f.project).unwrap().contains(&profile.name));
    assert!(load(&profile.name, &f.project).is_err());
    f.manager
        .enable("registry-fixture", PluginScope::Local)
        .unwrap();
    assert!(load(&profile.name, &f.project).is_ok());
    f.manager
        .uninstall("registry-fixture", PluginScope::Local)
        .unwrap();
    assert!(load(&profile.name, &f.project).is_err());
    assert!(!list(&f.project).unwrap().contains(&profile.name));
}
