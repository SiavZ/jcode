// Purpose: Compare project and global skill priority across combinations, overlays and reloads.
// Invariants: Keep workspace skills session-local and verify loading and reloading choose the same global winner.
// Outbound module/file tree:
// crates/jcode-base/src/skill_tests/discovery.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn project_skill_precedence_covers_all_source_combinations() {
    let _home = IsolatedHome::new();
    let scopes = [".jcode", ".agents", ".claude"];
    for mask in 1u32..8 {
        let temp = tempfile::tempdir().expect("tempdir");
        for (index, scope) in scopes.iter().enumerate() {
            if mask & (1 << index) != 0 {
                write_skill_file(
                    &temp.path().join(scope).join("skills"),
                    "demo",
                    &format!("---\nname: demo\ndescription: from {scope}\n---\n{scope}\n"),
                );
            }
        }
        let expected = scopes[mask.trailing_zeros() as usize];
        let overlay = SkillRegistry::load_project_overlay(Some(temp.path())).unwrap();
        let skill = overlay.get("demo").unwrap();
        assert_eq!(skill.content, expected, "source combination {mask}");
        assert_eq!(
            skill.path,
            temp.path().join(expected).join("skills/demo/SKILL.md")
        );

        let mut global = SkillRegistry::default();
        global
            .skills
            .insert("demo".into(), test_skill("demo", "global", "global").into());
        let effective = SkillRegistry::effective_for_working_dir(&global, Some(temp.path()));
        assert_eq!(effective.get("demo").unwrap().content, expected);
        // The combined loader uses the same ordering, even atop globals.
        global.load_project_local_dirs(Some(temp.path())).unwrap();
        assert_eq!(global.get("demo").unwrap().content, expected);
    }
}

#[test]
fn global_skill_precedence_is_identical_on_load_and_reload() {
    let home = IsolatedHome::new();
    let temp = &home.dir;
    let install = temp
        .path()
        .join("external/.claude/plugins/cache/test/plugin/1");
    for name in ["jcode-wins", "agents-wins", "plugin-only"] {
        write_plugin_skill(&install, name);
    }
    for name in ["jcode-wins", "agents-wins"] {
        write_test_skill(&temp.path().join("external"), ".agents", name);
    }
    write_skill_file(
        &temp.path().join("skills"),
        "jcode-wins",
        "---\nname: jcode-wins\ndescription: explicit jcode\n---\nJCODE\n",
    );
    let mut registry = SkillRegistry::load_global().unwrap();
    for reload in [false, true] {
        if reload {
            assert_eq!(registry.reload_global().unwrap(), 6);
        }
        assert_eq!(registry.get("jcode-wins").unwrap().content, "JCODE");
        assert_eq!(
            registry.get("jcode-wins").unwrap().path,
            temp.path().join("skills/jcode-wins/SKILL.md")
        );
        assert_eq!(
            registry.get("agents-wins").unwrap().path,
            temp.path()
                .join("external/.agents/skills/agents-wins/SKILL.md")
        );
        assert_eq!(
            registry.get("plugin-only").unwrap().path,
            install.join("skills/plugin-only/SKILL.md")
        );
    }
}

#[test]
fn load_for_working_dir_reads_project_local_jcode_skills() {
    let _home = IsolatedHome::new();
    let temp = tempfile::tempdir().expect("tempdir");
    write_test_skill(temp.path(), ".jcode", "wd-only");

    let registry = SkillRegistry::load_for_working_dir(Some(temp.path())).expect("load skills");

    let skill = registry
        .get("wd-only")
        .expect("working-dir local skill should load");
    assert_eq!(skill.description, "Test skill wd-only");
    assert!(skill.path.starts_with(temp.path()));
}

#[test]
fn load_for_working_dir_reads_project_local_agents_skills() {
    let _home = IsolatedHome::new();
    let temp = tempfile::tempdir().expect("tempdir");
    write_test_skill(temp.path(), ".agents", "agents-only");

    let registry = SkillRegistry::load_for_working_dir(Some(temp.path())).expect("load skills");

    let skill = registry
        .get("agents-only")
        .expect("project-local .agents skill should load");
    assert_eq!(skill.description, "Test skill agents-only");
    assert!(skill.path.starts_with(temp.path()));
}

#[test]
fn project_overlay_is_session_scoped_and_composes_over_globals() {
    let _home = IsolatedHome::new();
    let temp = tempfile::tempdir().expect("tempdir");
    write_test_skill(temp.path(), ".jcode", "session-skill");

    // The overlay resolves against the given workspace root, not the
    // process cwd or a shared registry (issue #457).
    let overlay = SkillRegistry::load_project_overlay(Some(temp.path())).expect("load overlay");
    assert!(overlay.get("session-skill").is_some());

    // A different workspace root sees nothing from this project.
    let other = tempfile::tempdir().expect("tempdir");
    let other_overlay =
        SkillRegistry::load_project_overlay(Some(other.path())).expect("load overlay");
    assert!(other_overlay.get("session-skill").is_none());

    // Effective set = base globals + overlay, with overlay winning on name.
    let mut base = SkillRegistry::default();
    base.skills.insert(
        "session-skill".to_string(),
        test_skill("session-skill", "global variant", "global body").into(),
    );
    let effective = SkillRegistry::effective_for_working_dir(&base, Some(temp.path()));
    let skill = effective
        .get("session-skill")
        .expect("overlay skill should be present");
    assert!(
        skill.path.starts_with(temp.path()),
        "project-local overlay must win over a same-named global skill"
    );
}

#[test]
fn reload_global_excludes_project_local_skills() {
    // chdir is process-global; the guard also serializes env-sensitive tests.
    let _home = IsolatedHome::new();
    let temp = tempfile::tempdir().expect("tempdir");
    write_test_skill(temp.path(), ".jcode", "session-skill");

    let prev_cwd = std::env::current_dir().expect("cwd");
    // reload_global must not pick up project-local skills even when the
    // process cwd contains them (daemon startup cwd independence).
    std::env::set_current_dir(temp.path()).expect("chdir");
    let mut registry = SkillRegistry::default();
    let result = registry.reload_global();
    std::env::set_current_dir(prev_cwd).expect("restore cwd");

    result.expect("reload skills");
    assert!(
        registry.get("session-skill").is_none(),
        "shared/global reload must never absorb project-local skills"
    );
}
