// Purpose: Verify skill clipping, identity, session time, swarm reminders and Desktop or CLI self-development guidance.
// Invariants: Compare full and split prompts and ensure immutable session context is absent from per-turn text.
// Outbound module/file tree:
// crates/jcode-base/src/prompt_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/prompt/session.rs
// ├── crates/jcode-base/src/prompt_tests/agents.rs
// ├── crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// └── external: tempfile [test]
use super::*;

#[path = "prompt_tests/agents.rs"]
mod agents;
#[path = "prompt_tests/guidance.rs"]
mod guidance_tests;

/// Verify the default system prompt does NOT identify as "Claude Code"
/// It's fine to say "powered by Claude" but not "Claude Code" (Anthropic's product)
#[test]
fn test_default_system_prompt_no_claude_code_identity() {
    let prompt = DEFAULT_SYSTEM_PROMPT.to_lowercase();

    assert!(
        !prompt.contains("claude code"),
        "DEFAULT_SYSTEM_PROMPT should NOT identify as 'Claude Code'. Found in system_prompt.md"
    );
    assert!(
        !prompt.contains("claude-code"),
        "DEFAULT_SYSTEM_PROMPT should NOT contain 'claude-code'. Found in system_prompt.md"
    );
}

#[test]
fn mermaid_prompt_module_follows_capability() {
    let (enabled, _) = build_system_prompt_split_with_capabilities(
        None,
        &[],
        false,
        None,
        None,
        PromptCapabilities { mermaid: true },
    );
    assert!(enabled.static_part.contains(MERMAID_PROMPT));

    let (disabled, _) = build_system_prompt_split_with_capabilities(
        None,
        &[],
        false,
        None,
        None,
        PromptCapabilities { mermaid: false },
    );
    assert!(!disabled.static_part.contains("Mermaid diagrams"));
    assert!(!disabled.static_part.contains("fenced `mermaid` code block"));
}

/// Verify skill prompts don't accidentally introduce "Claude Code" identity
#[test]
fn test_skill_prompt_integration() {
    // A real `~/.jcode/system-prompt.md` (or another test's) replaces the
    // default base prompt, so build against an empty jcode home.
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    // Test that a skill prompt is properly appended and doesn't break anything
    let skill_prompt = "You are helping with a debugging task.";
    let prompt = build_system_prompt(Some(skill_prompt), &[]);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }

    // The prompt should contain our default system prompt
    // Identity line reworded in 24838926e ("docs: refine base agent guidance").
    assert!(prompt.contains("You are Jcode."));

    // The prompt should contain the skill prompt
    assert!(prompt.contains(skill_prompt));

    // The base prompt parts (excluding user-provided instruction files) should NOT contain
    // "Claude Code". We check DEFAULT_SYSTEM_PROMPT separately since user files may
    // legitimately contain it.
    let default_lower = DEFAULT_SYSTEM_PROMPT.to_lowercase();
    assert!(
        !default_lower.contains("claude code"),
        "DEFAULT_SYSTEM_PROMPT should NOT identify as 'Claude Code'"
    );
}

#[test]
fn skill_description_collapses_whitespace_without_clipping_short_text() {
    assert_eq!(
        clip_skill_description("  Build\n\tand   test the project.  "),
        "Build and test the project."
    );
}

#[test]
fn skill_description_clips_to_the_character_limit_with_ellipsis() {
    let clipped = clip_skill_description(&"a".repeat(SKILL_DESC_MAX_CHARS + 20));

    assert_eq!(clipped.chars().count(), SKILL_DESC_MAX_CHARS);
    assert!(clipped.ends_with('…'));
}

#[test]
fn skill_description_clipping_is_utf8_safe() {
    let clipped = clip_skill_description(&"ж".repeat(SKILL_DESC_MAX_CHARS + 20));

    assert_eq!(clipped.chars().count(), SKILL_DESC_MAX_CHARS);
    assert_eq!(
        clipped
            .chars()
            .filter(|character| *character == 'ж')
            .count(),
        SKILL_DESC_MAX_CHARS - 1
    );
    assert!(clipped.ends_with('…'));
}

#[test]
fn full_and_split_prompt_builders_use_the_same_one_line_skill_descriptions() {
    let skills = vec![SkillInfo {
        name: "example".to_string(),
        description: format!("First line\n\t{}", "д".repeat(SKILL_DESC_MAX_CHARS + 20)),
    }];
    let expected = build_available_skills_section(&skills).expect("skills section");

    let (full, full_info) = build_system_prompt_full(None, &skills, false, None, None);
    let (split, split_info) = build_system_prompt_split(None, &skills, false, None, None);

    assert!(full.contains(&expected));
    assert!(split.static_part.contains(&expected));
    assert_eq!(full_info.skills_chars, expected.len());
    assert_eq!(split_info.skills_chars, expected.len());
    assert!(expected.contains("First line "));
    assert!(!expected.contains("First line\n"));
    let entry = expected
        .lines()
        .find(|line| line.starts_with("- `/example `"))
        .expect("example skill entry");
    assert!(entry.ends_with('…'));
}

#[test]
fn test_session_context_includes_time_timezone_and_system_info() {
    let context = build_session_context(None);
    assert!(context.contains("# Session Context"));
    assert!(context.contains("Time: "));
    assert!(context.contains("Timezone: "));
    assert!(context.contains("OS: "));
    assert!(context.contains("Architecture: "));
    assert!(context.contains("Jcode version: "));
    assert!(!context.contains("Working directory: "));
    assert!(!context.contains("Git:"));
}

#[test]
fn session_datetime_uses_the_supplied_local_date_time_and_offset() {
    use chrono::TimeZone;

    let local = chrono::FixedOffset::east_opt(5 * 60 * 60 + 30 * 60)
        .unwrap()
        .with_ymd_and_hms(2026, 8, 23, 0, 10, 9)
        .unwrap();

    assert_eq!(
        format_session_datetime(local),
        ["Date: 2026-08-23", "Time: 00:10:09", "Timezone: +05:30",]
    );
}

#[test]
fn session_datetime_formats_utc_fallback_deterministically() {
    use chrono::TimeZone;

    let utc = chrono::Utc
        .with_ymd_and_hms(2026, 8, 22, 18, 40, 6)
        .unwrap();

    assert_eq!(
        format_session_datetime(utc),
        ["Date: 2026-08-22", "Time: 18:40:06", "Timezone: UTC"]
    );
}

#[test]
fn test_split_prompt_does_not_inject_session_context_per_turn() {
    let (split, _info) = build_system_prompt_split(None, &[], false, None, None);
    assert!(!split.dynamic_part.contains("# Session Context"));
    assert!(!split.dynamic_part.contains("Time: "));
    assert!(!split.dynamic_part.contains("Timezone: UTC"));
}

#[test]
fn test_default_swarm_prompt_defines_lane_ownership_and_parallel_work() {
    assert!(DEFAULT_SWARM_PROMPT.len() < 600);
    assert!(!DEFAULT_SWARM_PROMPT.contains("<!--"));
    assert!(DEFAULT_SWARM_PROMPT.contains("named todo lane is the source of truth"));
    assert!(DEFAULT_SWARM_PROMPT.contains("prepopulated into the worker"));
    assert!(!DEFAULT_SWARM_PROMPT.contains("Pass `effort`"));
    assert!(DEFAULT_SWARM_PROMPT.contains("Spawn workers when work can be parallelized"));
    assert!(DEFAULT_SWARM_PROMPT.contains("Avoid reviewers, auditors"));
    assert!(DEFAULT_SWARM_PROMPT.contains("Only the root session may spawn agents"));
    assert!(DEFAULT_SWARM_PROMPT.contains("updates sync only to that lane"));
    assert!(DEFAULT_SWARM_PROMPT.contains("Missing lanes are created"));
    assert!(DEFAULT_SWARM_PROMPT.contains("report back"));
    assert!(!DEFAULT_SWARM_PROMPT.contains("swarm-deep"));
}

#[test]
fn test_non_selfdev_prompt_leaves_selfdev_guidance_to_the_tool_schema() {
    let prompt = build_system_prompt(None, &[]);
    assert!(!prompt.contains("Self-Development Access"));
    assert!(!prompt.contains("You have access to the `selfdev` tool in all sessions"));
    assert!(!prompt.contains("You are working on the jcode codebase itself."));
}

#[test]
fn test_selfdev_prompt_uses_full_selfdev_instructions() {
    let prompt = build_system_prompt_with_selfdev(None, &[], true);
    assert!(prompt.contains("You are working on the jcode codebase itself."));
    assert!(prompt.contains("launched from the TUI/root jcode context"));
    assert!(prompt.contains("selfdev build target=tui"));
    assert!(!prompt.contains("Self-Development Access"));
}

#[test]
fn test_split_selfdev_prompt_defaults_to_tui_focus_for_repo_root() {
    let repo_dir = std::path::Path::new("/tmp/jcode");
    let (split, _info) = build_system_prompt_split(None, &[], true, None, Some(repo_dir));
    assert!(
        split
            .static_part
            .contains("launched from the TUI/root jcode context")
    );
    assert!(split.static_part.contains("selfdev build target=tui"));
}

#[test]
fn test_selfdev_prompt_prefers_publish_flow_for_active_builds() {
    let prompt = build_system_prompt_with_selfdev(None, &[], true);
    assert!(prompt.contains("selfdev build-reload"));
    assert!(prompt.contains("selfdev build"));
    assert!(prompt.contains("cancel-build"));
    assert!(prompt.contains("selfdev reload"));
    assert!(prompt.contains("continue automatically without waiting for user input"));
}

#[test]
fn test_selfdev_prompt_welcomes_outside_contributions() {
    let full = build_system_prompt_with_selfdev(None, &[], true);
    let (split, _) = build_system_prompt_split(None, &[], true, None, None);

    for prompt in [&full, &split.static_part] {
        assert!(prompt.contains("Pull requests from everyone are welcome"));
        assert!(prompt.contains("Good PRs can be merged directly after review and validation"));
        assert!(prompt.contains("Do not require a maintainer-authored rewrite"));
        assert!(prompt.contains("preserve unrelated changes"));
        assert!(prompt.contains("merge a PR without user authorization"));
    }
}

#[test]
fn test_selfdev_prompt_template_placeholders_are_resolved() {
    let static_prompt = build_selfdev_prompt_static();
    let dynamic_prompt = build_selfdev_prompt();
    assert!(!static_prompt.contains("__DEBUG_SOCKET_BLOCK__"));
    assert!(!dynamic_prompt.contains("__DEBUG_SOCKET_BLOCK__"));
    assert!(!static_prompt.contains("__SELFDEV_MAINTAINER_BLOCK__"));
    assert!(!dynamic_prompt.contains("__SELFDEV_MAINTAINER_BLOCK__"));
    assert!(!static_prompt.contains("__SELFDEV_PRODUCT_FOCUS__"));
    assert!(!dynamic_prompt.contains("__SELFDEV_PRODUCT_FOCUS__"));
    assert_eq!(static_prompt, dynamic_prompt);
}

#[test]
fn split_prompt_estimated_tokens_is_positive_when_populated() {
    let (split, _info) = build_system_prompt_split(None, &[], false, None, None);
    assert!(split.chars() > 0);
    assert!(split.estimated_tokens() > 0);
}

#[test]
fn swarm_reminder_is_appended_to_user_message_only_in_swarm_mode() {
    use crate::prompt::{SWARM_USER_MESSAGE_REMINDER, with_swarm_user_message_reminder};

    assert!(is_swarm_effort("swarm"));
    assert!(is_swarm_effort("  Swarm "));
    assert!(!is_swarm_effort("xhigh"));
    assert!(!is_swarm_effort("swarm-deep"));

    assert_eq!(
        with_swarm_user_message_reminder("fix it", Some("high")),
        "fix it"
    );
    assert_eq!(with_swarm_user_message_reminder("fix it", None), "fix it");

    let with = with_swarm_user_message_reminder("fix it  ", Some("swarm"));
    assert_eq!(with, format!("fix it\n\n{SWARM_USER_MESSAGE_REMINDER}"));
    // Idempotent.
    assert_eq!(with_swarm_user_message_reminder(&with, Some("swarm")), with);
    let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
    assert_eq!(with_swarm_user_message_reminder(&wake, Some("swarm")), wake);
    assert!(with.contains("Delegate substantive work to workers."));
}

#[test]
fn swarm_mode_does_not_change_system_prompt() {
    let (split, _) = build_system_prompt_split(None, &[], false, None, None);
    assert!(!split.static_part.contains("Deep Task Graph"));
    assert!(!split.dynamic_part.contains("Deep Task Graph"));
    assert!(!split.dynamic_part.contains("# Swarm Effort"));
}

#[test]
fn swarm_mode_effort_classification() {
    use crate::prompt::is_swarm_mode_effort;
    for level in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        assert!(!is_swarm_mode_effort(level), "{level}");
    }
    assert!(is_swarm_mode_effort("swarm"));
}

fn desktop_prompt_checkout() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("crates/jcode-desktop-ui/src")).unwrap();
    std::fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname = 'jcode-desktop'\nversion = '0.1.0'\n",
    )
    .unwrap();
    root
}

#[test]
fn desktop_prompt_auto_detects_and_overrides_cli_in_full_and_split_modes() {
    let root = desktop_prompt_checkout();
    for relative in ["", "crates/jcode-desktop-ui/src"] {
        let cwd = root.path().join(relative);
        for cli_selfdev in [false, true] {
            let (full, full_info) =
                build_system_prompt_full(None, &[], cli_selfdev, None, Some(&cwd));
            let (split, split_info) =
                build_system_prompt_split(None, &[], cli_selfdev, None, Some(&cwd));
            for prompt in [&full, &split.static_part] {
                assert!(prompt.contains("# Jcode Desktop Self-Development Mode"));
                assert!(prompt.contains(DESKTOP_SELFDEV_MODE_PROMPT));
                assert!(!prompt.contains("# Self-Development Mode"));
                assert!(!prompt.contains("selfdev build target=tui"));
                assert!(!prompt.contains("You are working on the jcode codebase itself."));
            }
            assert!(
                !split
                    .dynamic_part
                    .contains("# Jcode Desktop Self-Development Mode")
            );
            assert_eq!(full_info.selfdev_chars, DESKTOP_SELFDEV_MODE_PROMPT.len());
            assert_eq!(split_info.selfdev_chars, DESKTOP_SELFDEV_MODE_PROMPT.len());
        }
        assert!(build_session_context(Some(&cwd)).contains("Self-development mode: desktop"));
    }
}

#[test]
fn desktop_prompt_leaves_normal_and_cli_sessions_unchanged() {
    assert!(!is_desktop_working_dir(None));
    let unrelated = tempfile::tempdir().unwrap();
    for cli_selfdev in [false, true] {
        let (full, full_info) =
            build_system_prompt_full(None, &[], cli_selfdev, None, Some(unrelated.path()));
        let (split, split_info) =
            build_system_prompt_split(None, &[], cli_selfdev, None, Some(unrelated.path()));
        for prompt in [&full, &split.static_part] {
            assert!(!prompt.contains("# Jcode Desktop Self-Development Mode"));
            assert_eq!(prompt.contains("# Self-Development Mode"), cli_selfdev);
        }
        assert_eq!(full_info.selfdev_chars > 0, cli_selfdev);
        assert_eq!(split_info.selfdev_chars > 0, cli_selfdev);
    }
    assert!(
        !build_session_context(Some(unrelated.path())).contains("Self-development mode: desktop")
    );
}

#[test]
fn desktop_prompt_documents_safe_product_specific_workflow() {
    for action in [
        "status",
        "build",
        "reload",
        "build-reload",
        "reload-bridge",
        "test",
        "screenshot",
        "inspect",
    ] {
        assert!(DESKTOP_SELFDEV_MODE_PROMPT.contains(&format!("`{action}`")));
    }
    for instruction in [
        "desktop_selfdev",
        "Ctrl+R",
        "must not rebuild the CLI",
        "preserving the current application state",
        "require a safe restart, not UI hot reload",
        "scripts/screenshot.py",
        "Do not depend on niri",
    ] {
        assert!(
            DESKTOP_SELFDEV_MODE_PROMPT.contains(instruction),
            "missing {instruction}"
        );
    }
}

#[cfg(unix)]
#[test]
fn desktop_prompt_detects_symlinked_nested_working_directory() {
    let root = desktop_prompt_checkout();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("renamed-ui");
    std::os::unix::fs::symlink(root.path().join("crates/jcode-desktop-ui/src"), &link).unwrap();
    let (full, _) = build_system_prompt_full(None, &[], false, None, Some(&link));
    let (split, _) = build_system_prompt_split(None, &[], false, None, Some(&link));
    assert!(full.contains(DESKTOP_SELFDEV_MODE_PROMPT));
    assert!(split.static_part.contains(DESKTOP_SELFDEV_MODE_PROMPT));
}
