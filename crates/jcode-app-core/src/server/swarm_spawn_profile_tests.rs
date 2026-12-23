// Purpose: Check unknown profiles, persona placement, constrained allowlists and headed preparation.
// Invariants: Persist the parent and definition intersection before opening a worker window.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile_tools.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// └── external: tempfile [test]

use super::*;

struct Home(Option<std::ffi::OsString>);
impl Drop for Home {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

fn isolated_home(home: &std::path::Path) -> Home {
    let restore = Home(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home);
    restore
}

fn write_profile(project: &std::path::Path, name: &str, source: &str) {
    let dir = project.join(".jcode/agents");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{name}.md")), source).unwrap();
}

#[test]
fn no_request_resolves_to_none_and_unknown_lists_choices() {
    let _lock = crate::storage::lock_test_env();
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _home = isolated_home(home.path());
    let dir = project.path().to_str();
    assert!(resolve(None, dir).unwrap().is_none());
    assert!(resolve(Some("  "), None).unwrap().is_none());
    let (mut plain, _) = resolve_spawn(None, None, &Default::default(), None, None, false).unwrap();
    inherit_parent_policy("cwdless-coordinator", &mut plain).unwrap();
    assert!(plain.is_none(), "a plain worker does not need a project");
    let _parent = crate::tool::register_session_tool_policy(
        "cwdless-coordinator",
        Some(std::collections::HashSet::from(["read".into()])),
        std::collections::HashSet::new(),
    );
    inherit_parent_policy("cwdless-coordinator", &mut plain).unwrap();
    let (persona, ceiling) = plain.unwrap();
    assert!(persona.instructions.is_empty());
    assert_eq!(ceiling.tools, Some(vec!["read".into()]));
    let error = resolve(Some("reviewer"), dir).unwrap_err().to_string();
    assert!(error.contains("no profiles"), "{error}");

    write_profile(project.path(), "tester", "Test things.\n");
    let error = resolve(Some("reviewer"), dir).unwrap_err().to_string();
    assert!(error.contains("Available: tester"), "{error}");
    assert!(resolve(Some("tester"), None).is_err());
}

#[test]
fn oversized_persona_fails_before_any_worker_exists() {
    let _lock = crate::storage::lock_test_env();
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _home = isolated_home(home.path());
    write_profile(
        project.path(),
        "big",
        &"x".repeat(MAX_WORKER_PERSONA_BYTES + 1),
    );
    let error = resolve(Some("big"), project.path().to_str()).unwrap_err();
    assert!(error.to_string().contains("persona limit"), "{error}");
}

#[test]
fn visible_persona_follows_the_opening_session_context_and_narrowing_persists() {
    let _lock = crate::storage::lock_test_env();
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _home = isolated_home(home.path());
    write_profile(
        project.path(),
        "reviewer",
        "---\ntools: Read, Grep\ndisallowedTools: [Bash]\n---\nReview only.\n",
    );
    let worker = resolve(Some("reviewer"), project.path().to_str())
        .unwrap()
        .unwrap();
    let mut session = crate::session::Session::create(None, None);
    session.working_dir = project.path().to_str().map(str::to_string);
    session.save_prepared().unwrap();

    persist_to_prepared(&session.id, &worker).unwrap();
    let loaded = crate::session::Session::load(&session.id).unwrap();
    assert!(loaded.has_session_context_message());
    let persona = format!("{:?}", loaded.messages.last().unwrap().content);
    assert!(persona.contains("# Agent persona: reviewer"), "{persona}");
    let restriction = loaded.tool_restriction.unwrap();
    assert_eq!(
        restriction.tools,
        Some(vec!["read".to_string(), "agentgrep".to_string()])
    );
    assert_eq!(restriction.disallowed_tools, vec!["bash".to_string()]);
}

#[test]
fn constrained_and_invalid_worker_allowlists_stay_empty_in_definition_and_legacy_paths() {
    let _lock = crate::storage::lock_test_env();
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _home = isolated_home(home.path());
    std::fs::create_dir_all(home.path().join("agents")).unwrap();
    for (name, header) in [
        (
            "definition-default",
            "name: definition-default\ndescription: default\n",
        ),
        ("legacy-default", ""),
    ] {
        std::fs::write(
            home.path().join(format!("agents/{name}.md")),
            format!("---\n{header}---\nReview safely.\n"),
        )
        .unwrap();
        let (worker, _) = resolve_spawn(
            Some(name),
            project.path().to_str(),
            &Default::default(),
            None,
            None,
            false,
        )
        .unwrap();
        let worker = worker.unwrap();
        assert_eq!(
            worker.1.tools, None,
            "{name}: absent list must retain inheritance"
        );
        let original = std::collections::HashSet::from(["bash".into(), "read".into()]);
        let mut allowed = Some(original.clone());
        crate::tool::policy::apply_tool_restriction(
            &mut allowed,
            &mut Default::default(),
            Some(&worker.1),
        );
        assert_eq!(
            allowed,
            Some(original),
            "{name}: absent list changed the parent grant"
        );
    }
    for (name, header) in [
        (
            "definition-bounded",
            "name: definition-bounded\ndescription: bounded\ntools: ['Bash(git push *)', 'Totally Unknown!']\n",
        ),
        ("legacy-bounded", "tools: ['Bash(git push *)']\n"),
        ("legacy-invalid", "tools: false\n"),
        ("legacy-empty", "tools: []\n"),
    ] {
        std::fs::write(
            home.path().join(format!("agents/{name}.md")),
            format!("---\n{header}---\nReview safely.\n"),
        )
        .unwrap();
        let (worker, _) = resolve_spawn(
            Some(name),
            project.path().to_str(),
            &Default::default(),
            None,
            None,
            false,
        )
        .unwrap();
        let worker = worker.unwrap();
        assert_eq!(worker.1.tools, Some(Vec::new()), "{name}");
        let mut allowed = Some(std::collections::HashSet::from([
            "bash".into(),
            "read".into(),
        ]));
        let mut denied = std::collections::HashSet::from(["write".into()]);
        crate::tool::policy::apply_tool_restriction(&mut allowed, &mut denied, Some(&worker.1));
        assert_eq!(
            allowed,
            Some(Default::default()),
            "{name} widened an empty grant"
        );
        assert!(denied.contains("write"));
        let mut session = crate::session::Session::create(None, None);
        session.save_prepared().unwrap();
        persist_to_prepared(&session.id, &worker).unwrap();
        assert_eq!(
            crate::session::Session::load(&session.id)
                .unwrap()
                .tool_restriction
                .unwrap()
                .tools,
            Some(Vec::new())
        );
    }
}

#[test]
fn headed_preparation_persists_parent_and_definition_intersection_before_launch() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = isolated_home(home.path());
    let parent_id = "headed-parent-ceiling";
    let parent = crate::tool::register_session_tool_policy_with_grant(
        parent_id,
        Some(std::collections::HashSet::from([
            "read".into(),
            "bash".into(),
            "edit".into(),
        ])),
        std::collections::HashSet::from(["write".into()]),
        Some(crate::tool::PolicyGrant::new(
            Some(std::collections::HashSet::from([
                "read".into(),
                "edit".into(),
            ])),
            std::collections::HashSet::from(["bash".into()]),
        )),
    );
    let mut worker = Some((
        AgentProfile {
            name: "reviewer".into(),
            instructions: "Review only.".into(),
            instruction_sources: Vec::new(),
        },
        ToolNarrowing {
            tools: Some(vec!["read".into(), "bash".into()]),
            disallowed_tools: vec!["edit".into()],
        },
    ));
    inherit_parent_policy(parent_id, &mut worker).unwrap();
    let mut session = crate::session::Session::create(None, None);
    session.save_prepared().unwrap();
    persist_to_prepared(&session.id, &worker.unwrap()).unwrap();
    let loaded = crate::session::Session::load(&session.id).unwrap();
    let ceiling = loaded.tool_restriction.unwrap();
    assert_eq!(ceiling.tools, Some(vec!["read".into()]));
    assert_eq!(ceiling.disallowed_tools, vec!["bash", "edit", "write"]);
    assert!(format!("{:?}", loaded.messages).contains("Review only."));
    drop(parent);
    crate::tool::clear_session_tool_policy(parent_id);
}
