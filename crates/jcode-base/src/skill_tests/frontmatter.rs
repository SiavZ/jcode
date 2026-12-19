// Purpose: Exercise YAML variants, prompt substitutions, missing descriptions, rejected files and invocation restrictions.
// Invariants: Retain valid siblings and report malformed files without lifting user-only restrictions.
// Outbound module/file tree:
// crates/jcode-base/src/skill_tests/frontmatter.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use crate::skill::parse::description_from_body;

#[test]
fn allowed_tools_accepts_legacy_string_sequence_and_absence() {
    let temp = tempfile::tempdir().expect("temp dir");
    let cases = [
        (
            "allowed-tools: bash, read, write\n",
            Some(vec!["bash", "read", "write"]),
        ),
        (
            "allowed-tools:\n  - bash\n  - read\n  - write\n",
            Some(vec!["bash", "read", "write"]),
        ),
        ("", None),
    ];

    for (index, (allowed_tools, expected)) in cases.into_iter().enumerate() {
        let path = temp.path().join(format!("skill-{index}.md"));
        std::fs::write(
            &path,
            format!("---\nname: test\ndescription: Test skill\n{allowed_tools}---\n\nBody\n"),
        )
        .expect("write skill");
        let skill = SkillRegistry::parse_skill_inner(&path).expect("parse skill");
        let expected = expected.map(|tools| {
            tools
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<String>>()
        });
        assert_eq!(skill.allowed_tools, expected);
    }
}

#[test]
fn allowed_tools_rejects_non_string_sequence_values() {
    let temp = tempfile::tempdir().expect("temp dir");
    let path = temp.path().join("SKILL.md");
    std::fs::write(
        &path,
        "---\nname: test\ndescription: Test skill\nallowed-tools: [bash, 1]\n---\n\nBody\n",
    )
    .expect("write skill");

    assert!(SkillRegistry::parse_skill_inner(&path).is_err());
}

#[test]
fn claude_code_frontmatter_and_invocation_text() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skills_dir = temp.path().join("skills");
    // No `name:` (defaults to the folder), a `---` inside the description,
    // and the user-only flag.
    write_skill_file(
        &skills_dir,
        "deploy",
        "---\ndescription: Ship it --- carefully\ndisable-model-invocation: true\n---\n\nDeploy $ARGUMENTS using ${CLAUDE_SKILL_DIR}/run.sh\n",
    );

    let mut registry = SkillRegistry::default();
    registry.load_from_dir(&skills_dir).expect("load skills");
    let skill = registry.get("deploy").expect("named after its folder");
    assert_eq!(skill.description, "Ship it --- carefully");
    assert!(skill.disable_model_invocation);

    let dir = skills_dir.join("deploy").display().to_string();
    assert_eq!(
        skill.invocation_text("staging"),
        format!("Base directory for this skill: {dir}\n\nDeploy staging using {dir}/run.sh")
    );
}

#[test]
fn missing_description_comes_from_the_body_like_claude_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skills_dir = temp.path().join("skills");
    write_skill_file(
        &skills_dir,
        "notes",
        "---\nname: notes\n---\n\n# Take meeting notes\n\nBody.\n",
    );
    write_skill_file(
        &skills_dir,
        "blank",
        "---\ndescription: \"\"\n---\n\nPlain first line\n",
    );
    let mut registry = SkillRegistry::default();
    registry.load_from_dir(&skills_dir).expect("load skills");
    assert_eq!(
        registry.get("notes").unwrap().description,
        "Take meeting notes"
    );
    assert_eq!(
        registry.get("blank").unwrap().description,
        "Plain first line"
    );
    assert_eq!(description_from_body(&"x".repeat(150)).chars().count(), 100);
}

#[test]
fn loose_frontmatter_values_load_like_claude_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skills_dir = temp.path().join("skills");
    write_skill_file(
        &skills_dir,
        "graph",
        "---\nname: graph\ndescription: Use the graph. Triggers on: explore, \"who calls\" #tag\nallowed-tools: [Read, Grep]\n---\n\nBody.\n",
    );
    let mut registry = SkillRegistry::default();
    registry.load_from_dir(&skills_dir).expect("load skills");
    let skill = registry
        .get("graph")
        .expect("loose description still parses");
    assert_eq!(
        skill.description,
        "Use the graph. Triggers on: explore, \"who calls\" #tag"
    );
    assert_eq!(
        skill.allowed_tools.as_deref(),
        Some(&["Read".to_string(), "Grep".to_string()][..])
    );
}

#[test]
fn malformed_skill_does_not_block_directory_loaders() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skills_dir = temp.path().join("skills");
    write_skill_file(
        &skills_dir,
        "valid",
        "---\nname: valid\ndescription: Valid skill\n---\n\nUse valid.\n",
    );
    write_skill_file(
        &skills_dir,
        "malformed",
        "---\nname: malformed\ndescription: Never closed\n\nBroken.\n",
    );

    let mut registry = SkillRegistry::default();
    registry
        .load_from_dir(&skills_dir)
        .expect("load skills while skipping malformed file");
    assert!(registry.contains("valid"));
    assert!(!registry.contains("malformed"));
    assert_eq!(registry.load_errors().len(), 1);

    let mut counted_registry = SkillRegistry::default();
    let count = counted_registry
        .load_from_dir_count(&skills_dir)
        .expect("count skills while skipping malformed file");
    assert_eq!(count, 1);
    assert!(counted_registry.contains("valid"));
    assert!(!counted_registry.contains("malformed"));
}

/// Field report: a third-party skill whose long unquoted description contained
/// `: ` ("Also covers 0.17.0-dev deltas: b.args...") was dropped by
/// `reload_all` with no error. The description length was a red herring; the
/// colon made the frontmatter invalid YAML.
#[test]
fn long_unquoted_description_containing_a_colon_still_loads() {
    let temp = tempfile::tempdir().unwrap();
    let description = format!(
        "Up-to-date Zig patterns for 0.17.0-dev. {} Also covers 0.17.0-dev deltas: b.args→run_cmd.addPassthruArgs(), std.gpu→std.spirv.",
        "Use when writing, reviewing, or debugging Zig code. ".repeat(24)
    );
    assert!(description.chars().count() > 1024);
    let path = write_skill_file(
        temp.path(),
        "zig",
        &format!(
            "---\nname: zig\ndescription: {description}\nlicense: MIT\ncompatibility:\n  - claude-code\n  - codex\nmetadata:\n  version: \"0.17.0-dev\"\n  note: nested: colon\nallowed-tools:\n  - bash\n  - read\n---\n\n# Zig\n"
        ),
    );
    let skill = SkillRegistry::parse_skill(&path).expect("skill should load");
    assert_eq!(skill.name, "zig");
    assert_eq!(skill.description, description);
    assert_eq!(
        skill.allowed_tools,
        Some(vec!["bash".to_string(), "read".to_string()])
    );
    assert_eq!(skill.content, "# Zig");
}

#[test]
fn lenient_frontmatter_handles_quotes_and_inline_tools() {
    let (frontmatter, _) = SkillRegistry::parse_frontmatter(
        "---\nname: \"quoted\"\ndescription: first: part\n  continued line\nallowed-tools: bash, read\nbroken: [unclosed\n---\nbody",
    )
    .unwrap();
    assert_eq!(frontmatter.name.as_deref(), Some("quoted"));
    assert_eq!(
        frontmatter.description.as_deref(),
        Some("first: part continued line")
    );
    assert!(matches!(
        frontmatter.allowed_tools,
        Some(AllowedTools::CommaDelimited(ref tools)) if tools == "bash, read"
    ));
}

#[test]
fn unloadable_skills_are_reported_instead_of_silently_skipped() {
    let temp = tempfile::tempdir().unwrap();
    write_skill_file(
        temp.path(),
        "good",
        "---\nname: good\ndescription: Works\n---\n\nbody\n",
    );
    let broken = write_skill_file(
        temp.path(),
        "broken",
        "---\nname: broken\ndescription: []\n---\n\nbody\n",
    );
    let no_frontmatter = write_skill_file(temp.path(), "plain", "# just markdown\n");

    let mut registry = SkillRegistry::default();
    assert_eq!(registry.load_from_dir_count(temp.path()).unwrap(), 1);
    assert!(registry.get("good").is_some());
    let errors = registry.load_errors();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].path, broken);
    assert!(
        errors[0].error.contains("description"),
        "{}",
        errors[0].error
    );
    assert_eq!(errors[1].path, no_frontmatter);
    assert!(errors[1].error.contains("Missing YAML frontmatter"));

    // Fixing the file clears its error on the next load, and snapshots that
    // merge an overlay carry the overlay's errors along.
    std::fs::write(
        &broken,
        "---\nname: broken\ndescription: Fixed\n---\n\nbody\n",
    )
    .unwrap();
    let mut merged = SkillRegistry::default();
    merged.merge_overlay(registry.clone());
    assert_eq!(merged.load_errors().len(), 2);
    assert_eq!(registry.load_from_dir_count(temp.path()).unwrap(), 2);
    assert_eq!(registry.load_errors().len(), 1);
}

#[test]
fn lenient_frontmatter_preserves_user_only_plugin_skills() {
    let temp = tempfile::tempdir().unwrap();
    let path = write_skill_file(
        temp.path(),
        "user-only",
        "---\ndescription: first: part\n  continued line\ndisable-model-invocation: true\nmetadata:\n  note: nested: colon\n---\nRun on request.\n",
    );
    let skill = SkillRegistry::parse_skill(&path).unwrap();
    assert_eq!(skill.name, "user-only");
    assert_eq!(skill.description, "first: part continued line");
    assert!(skill.disable_model_invocation);
}
