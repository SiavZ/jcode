// Purpose: Exercise snapshot sharing, reload isolation, invocation parsing, sorted lookup, memory conversion and endorsements.
// Invariants: Share immutable payloads across snapshots and isolate temporary skill stores from real user directories.
// Outbound module/file tree:
// crates/jcode-base/src/skill_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/endorsed.rs
// ├── crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/skill/invocation.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill_tests/discovery.rs
// ├── crates/jcode-base/src/skill_tests/frontmatter.rs
// ├── crates/jcode-base/src/skill_tests/plugins.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn registry_snapshots_share_immutable_skill_payloads() {
    let mut registry = SkillRegistry::default();
    let body = "Large immutable skill body.\n".repeat(8192);
    registry.insert_loaded_skill(test_skill("shared", "shared description", &body));
    let snapshots: Vec<_> = (0..48).map(|_| registry.clone()).collect();
    let original = registry.get("shared").unwrap();
    for snapshot in &snapshots {
        let skill = snapshot.get("shared").unwrap();
        assert!(std::ptr::eq(original, skill));
        assert_eq!(skill.content, body);
        assert_eq!(
            snapshot.get("shared").unwrap().get_prompt(),
            original.get_prompt()
        );
    }
    // Every retained snapshot refers to the same body and normalized search
    // allocation, rather than merely avoiding a transient clone operation.
    assert_eq!(
        Arc::strong_count(registry.skills.get("shared").unwrap()),
        49
    );
}

#[test]
fn reloading_skill_replaces_only_the_mutated_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let path = write_skill_file(
        temp.path(),
        "reloadable",
        "---\nname: reloadable\ndescription: Original\n---\n\nOriginal body\n",
    );
    let mut registry = SkillRegistry::default();
    registry.insert_loaded_skill(SkillRegistry::parse_skill(&path).unwrap());
    let snapshot = registry.clone();
    let old_prompt = snapshot.get("reloadable").unwrap().get_prompt();
    std::fs::write(
        &path,
        "---\nname: reloadable\ndescription: Updated\n---\n\nUpdated body\n",
    )
    .unwrap();
    assert!(registry.reload("reloadable").unwrap());
    assert!(
        registry
            .get("reloadable")
            .unwrap()
            .content
            .contains("Updated body")
    );
    assert!(
        snapshot
            .get("reloadable")
            .unwrap()
            .content
            .contains("Original body")
    );
    assert_eq!(snapshot.get("reloadable").unwrap().get_prompt(), old_prompt);
    assert!(!std::ptr::eq(
        registry.get("reloadable").unwrap(),
        snapshot.get("reloadable").unwrap()
    ));
    std::fs::remove_file(path).unwrap();
    assert!(!registry.reload("reloadable").unwrap());
    assert!(snapshot.get("reloadable").is_some());
}

/// Points `JCODE_HOME` at an empty temp dir for the test's lifetime, so
/// global skills and Claude plugins resolve there instead of the real home.
struct IsolatedHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous: Option<std::ffi::OsString>,
    dir: tempfile::TempDir,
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
            dir,
        }
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

fn test_skill(name: &str, description: &str, content: &str) -> Skill {
    Skill {
        name: name.to_string(),
        description: description.to_string(),
        allowed_tools: None,
        disable_model_invocation: false,
        content: content.to_string(),
        path: PathBuf::from(format!("/tmp/{name}/SKILL.md")),
        search_text: std::sync::OnceLock::from(build_skill_search_text(name, description, content)),
    }
}

fn write_test_skill(root: &Path, scope: &str, name: &str) {
    let dir = root.join(scope).join("skills").join(name);
    std::fs::create_dir_all(&dir).expect("create skill dir");
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Test skill {name}\n---\n\nUse {name}.\n"),
    )
    .expect("write skill");
}

fn write_skill_file(skills_dir: &Path, name: &str, content: &str) -> PathBuf {
    let dir = skills_dir.join(name);
    std::fs::create_dir_all(&dir).expect("create skill dir");
    let path = dir.join("SKILL.md");
    std::fs::write(&path, content).expect("write skill");
    path
}

#[cfg(unix)]
#[test]
fn copy_skills_dir_skips_skill_already_imported_from_linked_source() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().expect("temp dir");
    let claude = temp.path().join("claude-skills");
    let skill = claude.join("s");
    std::fs::create_dir_all(skill.join("sub")).expect("create skill");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: s\ndescription: test skill\n---\nbody\n",
    )
    .expect("write skill");
    let readonly = skill.join("sub").join("obj");
    std::fs::write(&readonly, "x").expect("write obj");
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o444)).expect("chmod");
    let codex = temp.path().join("codex-skills");
    std::os::unix::fs::symlink(&claude, &codex).expect("symlink");
    let dest = temp.path().join("jcode-skills");

    let first = SkillRegistry::copy_skills_dir(&claude, &dest);
    assert_eq!((first.copied, first.skipped, first.failed), (1, 0, 0));
    let second = SkillRegistry::copy_skills_dir(&codex, &dest);
    assert_eq!((second.copied, second.skipped, second.failed), (0, 1, 0));
    assert_eq!(
        std::fs::read_to_string(dest.join("s").join("sub").join("obj")).expect("read obj"),
        "x"
    );
}

#[test]
fn parse_invocation_supports_a_trailing_prompt() {
    assert_eq!(
        SkillRegistry::parse_invocation("/frontend-design build a settings page"),
        Some(SkillInvocation {
            name: "frontend-design",
            prompt: Some("build a settings page"),
        })
    );
    assert_eq!(
        SkillRegistry::parse_invocation("  /frontend-design   \"build a settings page\"  "),
        Some(SkillInvocation {
            name: "frontend-design",
            prompt: Some("build a settings page"),
        })
    );
}

#[test]
fn parse_invocation_handles_bare_and_incomplete_quoted_prompts_without_blocking() {
    assert_eq!(
        SkillRegistry::parse_invocation("/optimization"),
        Some(SkillInvocation {
            name: "optimization",
            prompt: None,
        })
    );
    assert_eq!(
        SkillRegistry::parse_invocation("/optimization \"make this faster"),
        Some(SkillInvocation {
            name: "optimization",
            prompt: Some("\"make this faster"),
        })
    );
    assert_eq!(SkillRegistry::parse_invocation("/"), None);
}

#[test]
fn parse_invocation_rejects_terminal_file_drop_paths() {
    for input in [
        "/tmp/screenshot.png",
        "/Users/example/My\\ File.txt inspect this",
        "/home/example/project/file.rs",
        "/.hidden-file",
        "/network\\share\\file.txt",
    ] {
        assert_eq!(
            SkillRegistry::parse_invocation(input),
            None,
            "filesystem path must not parse as a skill invocation: {input}"
        );
    }
}

#[test]
fn list_is_sorted_by_name_regardless_of_insertion_order() {
    // The "Available Skills" system-prompt section is built from `list()`.
    // The backing store is a HashMap (per-instance randomized iteration
    // order), and `current_skills_snapshot` can hand back a *different*
    // HashMap instance via its lock-contended `self.skills.clone()` fallback.
    // If `list()` did not sort, two snapshots of the same skill set could
    // serialize the section in different orders: a same-length but
    // different-bytes system prompt that silently busts the KV cache.
    let names = ["zebra", "alpha", "mango", "beta", "yak"];

    let mut reg_a = SkillRegistry::default();
    for name in names {
        reg_a
            .skills
            .insert(name.to_string(), test_skill(name, "d", "c").into());
    }

    // Build a second registry with the reverse insertion order to maximize
    // the chance of a differing HashMap layout.
    let mut reg_b = SkillRegistry::default();
    for name in names.iter().rev() {
        reg_b
            .skills
            .insert(name.to_string(), test_skill(name, "d", "c").into());
    }

    let order_a: Vec<&str> = reg_a.list().iter().map(|s| s.name.as_str()).collect();
    let order_b: Vec<&str> = reg_b.list().iter().map(|s| s.name.as_str()).collect();

    assert_eq!(order_a, vec!["alpha", "beta", "mango", "yak", "zebra"]);
    assert_eq!(
        order_a, order_b,
        "list() ordering must be identical across HashMap instances"
    );
}

#[test]
fn skill_as_memory_entry_formats_invocation_and_prompt() {
    let skill = test_skill(
        "firefox-browser",
        "Control Firefox browser sessions and logged-in pages",
        "Use this skill when you need to open websites, click buttons, or interact with browser pages.",
    );

    let entry = skill.as_memory_entry();

    assert_eq!(entry.id, "skill:firefox-browser");
    assert!(matches!(
        entry.category,
        crate::memory::MemoryCategory::Custom(ref name) if name == "Skills"
    ));
    assert!(entry.content.contains("/firefox-browser"));
    assert!(entry.content.contains("# Skill: firefox-browser"));
    assert_eq!(entry.source.as_deref(), Some("skill_registry"));
}

#[test]
fn endorsed_skills_have_unique_nonempty_metadata() {
    let endorsed = endorsed_skills();
    assert!(!endorsed.is_empty(), "expected at least one endorsed skill");

    let mut seen = std::collections::HashSet::new();
    for skill in endorsed {
        assert!(!skill.name.is_empty(), "endorsed skill name must be set");
        assert!(
            !skill.description.is_empty(),
            "endorsed skill {} needs a description",
            skill.name
        );
        assert!(
            !skill.category.is_empty(),
            "endorsed skill {} needs a category",
            skill.name
        );
        assert!(
            !skill.source.is_empty(),
            "endorsed skill {} needs a source",
            skill.name
        );
        assert!(
            !skill.name.starts_with('/'),
            "endorsed skill name should not include the leading slash"
        );
        if let Some(install) = skill.install {
            assert!(
                install.contains(skill.name),
                "endorsed skill {} install hint should reference its name",
                skill.name
            );
        }
        assert!(
            seen.insert(skill.name),
            "duplicate endorsed skill name: {}",
            skill.name
        );
    }
}

#[test]
fn endorsed_skills_include_nvidia_cuda_x_catalog() {
    let endorsed = endorsed_skills();
    // Spot-check representative NVIDIA CUDA-X skills sourced from the
    // official NVIDIA/skills catalog.
    for expected in [
        "cuopt-numerical-optimization-api-python",
        "cupynumeric-install",
        "accelerated-computing-cudf",
        "cudaq-guide",
        "tilegym-adding-cutile-kernel",
    ] {
        let skill = endorsed
            .iter()
            .find(|s| s.name == expected)
            .unwrap_or_else(|| panic!("expected endorsed NVIDIA skill {expected}"));
        assert_eq!(skill.category, "NVIDIA CUDA-X");
        assert!(
            skill
                .install
                .is_some_and(|cmd| cmd.contains("nvidia/skills")),
            "NVIDIA skill {expected} should have an nvidia/skills install hint"
        );
    }
}

#[test]
fn endorsed_skills_include_anthropic_frontend_design() {
    let skill = endorsed_skills()
        .iter()
        .find(|s| s.name == "frontend-design")
        .expect("expected endorsed Anthropic frontend-design skill");
    assert_eq!(skill.category, "Anthropic Design");
    assert!(
        skill.source.contains("anthropics/skills"),
        "frontend-design should be sourced from anthropics/skills"
    );
    assert!(
        skill
            .install
            .is_some_and(|cmd| cmd.contains("anthropics/skills")),
        "frontend-design should have an anthropics/skills install hint"
    );
}

#[test]
fn registry_contains_reports_loaded_skills() {
    let temp = tempfile::tempdir().expect("tempdir");
    write_test_skill(temp.path(), ".jcode", "present-skill");

    let registry = SkillRegistry::load_for_working_dir(Some(temp.path())).expect("load skills");
    assert!(registry.contains("present-skill"));
    assert!(!registry.contains("missing-skill"));
}

/// Write `SKILL.md` for `name` inside `<plugin_dir>/skills/<name>/`.
fn write_plugin_skill(plugin_dir: &Path, name: &str) {
    write_plugin_skill_with_description(plugin_dir, name, &format!("Plugin skill {name}"));
}

fn write_plugin_skill_with_description(plugin_dir: &Path, name: &str, description: &str) {
    let dir = plugin_dir.join("skills").join(name);
    std::fs::create_dir_all(&dir).expect("create plugin skill dir");
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n\nUse {name}.\n"),
    )
    .expect("write plugin skill");
}

#[path = "skill_tests/discovery.rs"]
mod discovery;
#[path = "skill_tests/frontmatter.rs"]
mod frontmatter;
#[path = "skill_tests/plugins.rs"]
mod plugins;
