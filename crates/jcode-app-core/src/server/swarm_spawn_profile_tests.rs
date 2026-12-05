//! Purpose: Check that a spawn resolves its agent profile and shapes a headed worker's prepared session.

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
    let restore = Home(std::env::var_os("JCODE_HOME"));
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
