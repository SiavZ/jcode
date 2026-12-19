// Purpose: Check replacement templates, additive overlays and preferred tool instructions in project and global directories.
// Invariants: Keep distinct identical files, suppress symlink duplicates and retain global guidance when a project file cannot be read.
// Outbound module/file tree:
// crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/prompt_tests.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn test_prompt_overlay_files_are_loaded_from_project_and_global_jcode_dirs() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    std::fs::create_dir_all(temp.path()).unwrap();
    std::fs::write(
        temp.path().join("prompt-overlay.md"),
        "global prompt overlay instructions",
    )
    .unwrap();

    let project_dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project_dir.path().join(".jcode")).unwrap();
    std::fs::write(
        project_dir.path().join(".jcode/prompt-overlay.md"),
        "project prompt overlay instructions",
    )
    .unwrap();

    let direct = load_prompt_overlay_files_from_dir(Some(project_dir.path()));

    assert!(direct.0.is_some(), "expected prompt overlay content");
    let direct_content = direct.0.unwrap();
    assert!(
        direct_content.contains("project prompt overlay instructions"),
        "expected project prompt overlay content"
    );
    assert!(
        direct_content.contains("global prompt overlay instructions"),
        "expected global prompt overlay content"
    );

    let (prompt, info) = build_system_prompt_full(None, &[], false, None, Some(project_dir.path()));
    assert!(prompt.contains("project prompt overlay instructions"));
    assert!(prompt.contains("global prompt overlay instructions"));
    assert!(info.prompt_overlay_chars > 0);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_preferred_tools_files_are_loaded_from_project_and_global_jcode_dirs() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    std::fs::create_dir_all(temp.path()).unwrap();
    std::fs::write(
        temp.path().join("preferred-tools.md"),
        "global preferred tools instructions",
    )
    .unwrap();

    let project_dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project_dir.path().join(".jcode")).unwrap();
    std::fs::write(
        project_dir.path().join(".jcode/preferred-tools.md"),
        "project preferred tools instructions",
    )
    .unwrap();

    let direct = load_preferred_tools_files_from_dir(Some(project_dir.path()));

    assert!(direct.0.is_some(), "expected preferred tools content");
    let direct_content = direct.0.unwrap();
    assert!(
        direct_content.contains("Project Preferred Tools (.jcode/preferred-tools.md)"),
        "expected project preferred tools section heading"
    );
    assert!(
        direct_content.contains("project preferred tools instructions"),
        "expected project preferred tools content"
    );
    assert!(
        direct_content.contains("Global Preferred Tools (~/.jcode/preferred-tools.md)"),
        "expected global preferred tools section heading"
    );
    assert!(
        direct_content.contains("global preferred tools instructions"),
        "expected global preferred tools content"
    );

    let (prompt, info) = build_system_prompt_full(None, &[], false, None, Some(project_dir.path()));
    assert!(prompt.contains("project preferred tools instructions"));
    assert!(prompt.contains("global preferred tools instructions"));
    assert!(info.preferred_tools_chars > 0);

    let (split, split_info) =
        build_system_prompt_split(None, &[], false, None, Some(project_dir.path()));
    assert!(
        split
            .static_part
            .contains("project preferred tools instructions")
    );
    assert!(
        split
            .static_part
            .contains("global preferred tools instructions")
    );
    assert!(split_info.preferred_tools_chars > 0);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

// Restore JCODE_HOME even when a regression assertion panics.
fn with_prompt_guidance_home(test: impl FnOnce(&Path)) {
    let _guard = crate::storage::lock_test_env();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    let home = tempfile::TempDir::new().unwrap();
    let jcode_dir = home.path().join(".jcode");
    std::fs::create_dir(&jcode_dir).unwrap();
    crate::env::set_var("JCODE_HOME", &jcode_dir);
    test(home.path());
}

#[test]
fn prompt_guidance_same_project_and_global_paths_are_loaded_once() {
    with_prompt_guidance_home(|home| {
        let overlay = "shared overlay marker\n";
        let tools = "shared preferred tools marker\n";
        std::fs::write(home.join(".jcode/prompt-overlay.md"), overlay).unwrap();
        std::fs::write(home.join(".jcode/preferred-tools.md"), tools).unwrap();

        let (full, full_info) = build_system_prompt_full(None, &[], false, None, Some(home));
        let (split, split_info) = build_system_prompt_split(None, &[], false, None, Some(home));
        for prompt in [&full, &split.static_part] {
            assert_eq!(prompt.matches(overlay.trim()).count(), 1);
            assert_eq!(prompt.matches(tools.trim()).count(), 1);
            assert!(prompt.contains("Project Prompt Overlay"));
            assert!(prompt.contains("Project Preferred Tools"));
            assert!(!prompt.contains("Global Prompt Overlay"));
            assert!(!prompt.contains("Global Preferred Tools"));
        }
        for info in [full_info, split_info] {
            assert_eq!(info.prompt_overlay_chars, overlay.len());
            assert_eq!(info.preferred_tools_chars, tools.len());
        }
    });
}

#[cfg(unix)]
#[test]
fn prompt_guidance_symlink_aliases_are_loaded_once() {
    with_prompt_guidance_home(|home| {
        let project = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(project.path().join(".jcode")).unwrap();
        for name in ["prompt-overlay.md", "preferred-tools.md"] {
            let global = home.join(".jcode").join(name);
            std::fs::write(&global, "shared symlink guidance").unwrap();
            std::os::unix::fs::symlink(&global, project.path().join(".jcode").join(name)).unwrap();
        }
        for (content, size) in [
            load_prompt_overlay_files_from_dir(Some(project.path())),
            load_preferred_tools_files_from_dir(Some(project.path())),
        ] {
            let content = content.unwrap();
            assert_eq!(content.matches("shared symlink guidance").count(), 1);
            assert!(content.starts_with("# Project"));
            assert!(!content.contains("# Global"));
            assert_eq!(size, "shared symlink guidance".len());
        }
    });
}

#[test]
fn prompt_guidance_distinct_files_with_identical_contents_are_both_loaded() {
    with_prompt_guidance_home(|home| {
        let project = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(project.path().join(".jcode")).unwrap();
        for name in ["prompt-overlay.md", "preferred-tools.md"] {
            for root in [home, project.path()] {
                std::fs::write(root.join(".jcode").join(name), "identical guidance").unwrap();
            }
        }
        for (content, size) in [
            load_prompt_overlay_files_from_dir(Some(project.path())),
            load_preferred_tools_files_from_dir(Some(project.path())),
        ] {
            let content = content.unwrap();
            assert_eq!(content.matches("identical guidance").count(), 2);
            assert!(content.find("# Project").unwrap() < content.find("# Global").unwrap());
            assert_eq!(size, 2 * "identical guidance".len());
        }
    });
}

#[test]
fn prompt_guidance_missing_or_unreadable_project_keeps_global_content() {
    with_prompt_guidance_home(|home| {
        let project = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(project.path().join(".jcode")).unwrap();
        for name in ["prompt-overlay.md", "preferred-tools.md"] {
            std::fs::write(home.join(".jcode").join(name), "global only").unwrap();
        }
        for unreadable in [false, true] {
            if unreadable {
                for name in ["prompt-overlay.md", "preferred-tools.md"] {
                    std::fs::write(project.path().join(".jcode").join(name), [0xff]).unwrap();
                }
            }
            for (content, size) in [
                load_prompt_overlay_files_from_dir(Some(project.path())),
                load_preferred_tools_files_from_dir(Some(project.path())),
            ] {
                let content = content.unwrap();
                assert_eq!(content.matches("global only").count(), 1);
                assert!(content.starts_with("# Global"));
                assert!(!content.contains("# Project"));
                assert_eq!(size, "global only".len());
            }
        }
    });
}

#[test]
fn test_swarm_prompt_prefers_project_then_global_then_default() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    std::fs::create_dir_all(temp.path()).unwrap();

    let project_dir = tempfile::TempDir::new().unwrap();

    // No override files: built-in default.
    let prompt = load_swarm_prompt(Some(project_dir.path()));
    assert_eq!(prompt, DEFAULT_SWARM_PROMPT.trim());

    // Global override wins over the default.
    std::fs::write(temp.path().join("swarm-prompt.md"), "global swarm routing").unwrap();
    let prompt = load_swarm_prompt(Some(project_dir.path()));
    assert_eq!(prompt, "global swarm routing");

    // Project override wins over global.
    std::fs::create_dir_all(project_dir.path().join(".jcode")).unwrap();
    std::fs::write(
        project_dir.path().join(".jcode/swarm-prompt.md"),
        "project swarm routing",
    )
    .unwrap();
    let prompt = load_swarm_prompt(Some(project_dir.path()));
    assert_eq!(prompt, "project swarm routing");

    // A blank project file falls through to global instead of going empty.
    std::fs::write(project_dir.path().join(".jcode/swarm-prompt.md"), "   \n").unwrap();
    let prompt = load_swarm_prompt(Some(project_dir.path()));
    assert_eq!(prompt, "global swarm routing");

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn project_system_prompt_file_replaces_default_base_prompt() {
    use crate::prompt::load_base_system_prompt;

    let dir = std::env::temp_dir().join(format!("jcode-sysprompt-{}", std::process::id()));
    let jcode_dir = dir.join(".jcode");
    std::fs::create_dir_all(&jcode_dir).unwrap();
    std::fs::write(
        jcode_dir.join("system-prompt.md"),
        "You are a custom agent.\n",
    )
    .unwrap();

    assert_eq!(
        load_base_system_prompt(Some(&dir)),
        "You are a custom agent."
    );

    let (prompt, _info) = build_system_prompt_full(None, &[], false, None, Some(&dir));
    assert!(prompt.contains("You are a custom agent."));
    assert!(!prompt.contains("Jcode is open source"));

    // Empty override falls back to the built-in default.
    std::fs::write(jcode_dir.join("system-prompt.md"), "   \n").unwrap();
    assert_eq!(load_base_system_prompt(Some(&dir)), DEFAULT_SYSTEM_PROMPT);

    std::fs::remove_dir_all(&dir).ok();
}
