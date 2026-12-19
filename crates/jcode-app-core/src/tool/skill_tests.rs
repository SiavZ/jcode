// Purpose: Check command schemas, aliases, endorsed entries and working directory isolation.
// Invariants: Use one registry across separate projects and verify project skills do not appear in other contexts.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/skill_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/skill.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// Points `JCODE_HOME` at an empty temp dir for the test's lifetime, so
/// global skills (`~/.claude/skills`, `~/.agents/skills`, `~/.jcode/skills`)
/// and Claude plugins resolve there instead of the developer's real home.
struct IsolatedHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous: Option<std::ffi::OsString>,
    _dir: tempfile::TempDir,
}

impl IsolatedHome {
    fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let dir = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", dir.path());
        Self {
            _lock: lock,
            previous,
            _dir: dir,
        }
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        match &self.previous {
            Some(previous) => crate::env::set_var("JCODE_HOME", previous),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

fn create_test_tool() -> SkillTool {
    let registry = Arc::new(RwLock::new(SkillRegistry::default()));
    SkillTool::new(registry)
}

fn create_test_tool_with_skill(name: &str) -> (SkillTool, tempfile::TempDir) {
    let temp_dir = tempfile::tempdir().unwrap();
    let skill_dir = temp_dir.path().join(".jcode").join("skills").join(name);
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
            skill_dir.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: Test skill\n---\n\n# Test Skill\n\nUse this test skill."
            ),
        )
        .unwrap();

    let registry = SkillRegistry::load_for_working_dir(Some(temp_dir.path())).unwrap();
    let tool = SkillTool::new(Arc::new(RwLock::new(registry)));
    (tool, temp_dir)
}

fn create_test_context() -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        message_id: "test-message".to_string(),
        tool_call_id: "test-tool-call".to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

#[test]
fn test_tool_name() {
    let tool = create_test_tool();
    assert_eq!(tool.name(), "skill_manage");
}

#[test]
fn test_tool_description() {
    let tool = create_test_tool();
    assert!(tool.description().contains("skill"));
}

#[test]
fn test_parameters_schema() {
    let tool = create_test_tool();
    let schema = tool.parameters_schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["action"].is_object());
    assert!(schema["properties"]["name"].is_object());
}

#[tokio::test]
async fn test_list_empty() {
    let _home = IsolatedHome::new();
    let tool = create_test_tool();
    let empty_project = tempfile::tempdir().unwrap();
    let mut ctx = create_test_context();
    ctx.working_dir = Some(empty_project.path().to_path_buf());
    let input = json!({"action": "list"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("No skills loaded"));
    // Even with no skills loaded, the endorsed catalog should be listed.
    assert!(result.output.contains("Endorsed skills"));
}

#[tokio::test]
async fn test_list_includes_endorsed_skills() {
    let _home = IsolatedHome::new();
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "list"});

    let result = tool.execute(input, ctx).await.unwrap();
    // Every endorsed skill should appear with an install-status marker.
    for endorsed in crate::skill::endorsed_skills() {
        assert!(
            result.output.contains(&format!("/{}", endorsed.name)),
            "expected endorsed skill /{} in:\n{}",
            endorsed.name,
            result.output
        );
    }
    // No skills are loaded in this tool, so they should be "not installed".
    assert!(result.output.contains("[not installed]"));
}

#[tokio::test]
async fn test_load_missing_name() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "load"});

    let result = tool.execute(input, ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("name"));
}

#[tokio::test]
async fn test_load_accepts_skill_alias_and_args() {
    let _home = IsolatedHome::new();
    let (tool, _temp_dir) = create_test_tool_with_skill("optimization");
    let ctx = create_test_context();
    let input = json!({"skill": "optimization", "args": "optimize this"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("## Skill: optimization"));
    assert_eq!(result.title.as_deref(), Some("skill: optimization"));
}

#[tokio::test]
async fn test_load_strips_leading_slash_from_name() {
    let _home = IsolatedHome::new();
    let (tool, _temp_dir) = create_test_tool_with_skill("optimization");
    let ctx = create_test_context();
    let input = json!({"action": "load", "name": "/optimization"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("## Skill: optimization"));
}

#[tokio::test]
async fn test_reload_missing_name() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "reload"});

    let result = tool.execute(input, ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("name"));
}

#[tokio::test]
async fn test_read_missing_name() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "read"});

    let result = tool.execute(input, ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("name"));
}

#[tokio::test]
async fn test_reload_nonexistent() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "reload", "name": "nonexistent"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("not found"));
}

#[tokio::test]
async fn test_unknown_action() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "invalid"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("Unknown action"));
}

#[tokio::test]
async fn test_reload_all() {
    let _home = IsolatedHome::new();
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "reload_all"});

    let result = tool.execute(input, ctx).await.unwrap();
    // JCODE_HOME is empty, so no global skill from the real home leaks in.
    assert!(
        result.output.contains("Reloaded 0 global skills"),
        "Expected 'Reloaded 0 global skills' in output, got: {}",
        result.output
    );
}

fn context_with_working_dir(dir: &std::path::Path) -> ToolContext {
    ToolContext {
        working_dir: Some(dir.to_path_buf()),
        ..create_test_context()
    }
}

fn write_project_skill(root: &std::path::Path, name: &str) {
    let skill_dir = root.join(".agents").join("skills").join(name);
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Project skill {name}\n---\n\nBody."),
    )
    .unwrap();
}

/// Issue #457: project-local skills must be session-scoped. Two contexts
/// with different working dirs share one registry but must each see only
/// their own project skills, immediately and without reload_all.
#[tokio::test]
async fn test_project_skills_are_scoped_to_tool_context_working_dir() {
    let _home = IsolatedHome::new();
    let tool = create_test_tool();
    let repo_a = tempfile::tempdir().unwrap();
    let repo_b = tempfile::tempdir().unwrap();
    write_project_skill(repo_a.path(), "repo-a-skill");
    write_project_skill(repo_b.path(), "repo-b-skill");

    // Immediately visible in each session without any reload.
    let list_a = tool
        .execute(
            json!({"action": "list"}),
            context_with_working_dir(repo_a.path()),
        )
        .await
        .unwrap();
    assert!(list_a.output.contains("repo-a-skill"));
    assert!(
        !list_a.output.contains("repo-b-skill"),
        "session A must not see session B's project skills"
    );

    let list_b = tool
        .execute(
            json!({"action": "list"}),
            context_with_working_dir(repo_b.path()),
        )
        .await
        .unwrap();
    assert!(list_b.output.contains("repo-b-skill"));
    assert!(!list_b.output.contains("repo-a-skill"));

    // reload_all in session A must not leak A's project skills into the
    // shared registry that session B reads.
    tool.execute(
        json!({"action": "reload_all"}),
        context_with_working_dir(repo_a.path()),
    )
    .await
    .unwrap();
    let shared = tool.registry.read().await;
    assert!(
        shared.get("repo-a-skill").is_none(),
        "shared registry must stay free of project-local skills"
    );
    drop(shared);

    // Skill file edits are visible without any reload/restart.
    let skill_md = repo_a.path().join(".agents/skills/repo-a-skill/SKILL.md");
    std::fs::write(
        &skill_md,
        "---\nname: repo-a-skill\ndescription: Updated description\n---\n\nNew body.",
    )
    .unwrap();
    let read = tool
        .execute(
            json!({"action": "read", "name": "repo-a-skill"}),
            context_with_working_dir(repo_a.path()),
        )
        .await
        .unwrap();
    assert!(
        read.output.contains("Updated description"),
        "skill edits must be visible without daemon restart, got: {}",
        read.output
    );
}
