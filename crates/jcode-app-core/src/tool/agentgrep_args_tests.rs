// Purpose: Verify scope flags, legacy aliases, defaults, outline targets and smart query fallback.
// Invariants: Keep exact files scoped and reject missing trace terms and empty unconstrained finds.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep_args_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_tests.rs
// ├── external: agentgrep [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn build_grep_args_includes_scope_flags() {
    let ctx = test_ctx(Path::new("/tmp/root"));
    let params = AgentGrepInput {
        mode: "grep".to_string(),
        query: Some("auth_status".to_string()),
        file: None,
        terms: None,
        regex: Some(true),
        path: Some("src".to_string()),
        glob: Some("src/**/*.rs".to_string()),
        file_type: Some("rs".to_string()),
        hidden: Some(true),
        no_ignore: Some(true),
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: Some(true),
    };

    let args = build_grep_args(&params, &ctx).unwrap();
    assert_eq!(args.query, "auth_status");
    assert!(args.regex);
    assert_eq!(args.file_type.as_deref(), Some("rs"));
    assert!(args.paths_only);
    assert!(args.hidden);
    assert!(args.no_ignore);
    assert_eq!(args.path.as_deref(), Some("/tmp/root/src"));
    assert_eq!(args.glob.as_deref(), Some("src/**/*.rs"));
}

#[test]
fn build_grep_args_drops_match_all_glob() {
    let ctx = test_ctx(Path::new("/tmp/root"));
    let params = AgentGrepInput {
        mode: "grep".to_string(),
        query: Some("agentgrep".to_string()),
        file: None,
        terms: None,
        regex: Some(false),
        path: Some(".".to_string()),
        glob: Some("**/*".to_string()),
        file_type: Some("rs".to_string()),
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let args = build_grep_args(&params, &ctx).unwrap();
    assert_eq!(args.query, "agentgrep");
    assert_eq!(args.file_type.as_deref(), Some("rs"));
    assert_eq!(args.path.as_deref(), Some("/tmp/root/."));
    assert_eq!(args.glob, None);
}

#[test]
fn build_grep_args_scopes_file_path_to_parent_and_exact_glob() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(temp.path().join("src/app.rs"), "fn auth_status() {}\n").expect("write file");

    let ctx = test_ctx(temp.path());
    let params = AgentGrepInput {
        mode: "grep".to_string(),
        query: Some("auth_status".to_string()),
        file: None,
        terms: None,
        regex: Some(false),
        path: Some("src/app.rs".to_string()),
        glob: Some("**/*.rs".to_string()),
        file_type: Some("rs".to_string()),
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let args = build_grep_args(&params, &ctx).unwrap();
    assert_eq!(
        args.path.as_deref(),
        Some(temp.path().join("src").to_string_lossy().as_ref())
    );
    assert_eq!(args.glob.as_deref(), Some("app.rs"));
}

#[test]
fn build_grep_and_find_args_scope_file_field_to_exact_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(temp.path().join("src/app.rs"), "fn auth_status() {}\n").expect("write file");

    let ctx = test_ctx(temp.path());
    let params = AgentGrepInput {
        mode: "grep".to_string(),
        query: Some("auth_status".to_string()),
        file: Some("src/app.rs".to_string()),
        terms: None,
        regex: Some(false),
        path: None,
        glob: Some("**/*.rs".to_string()),
        file_type: Some("rs".to_string()),
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let grep = build_grep_args(&params, &ctx).unwrap();
    let find = build_find_args(&params, &ctx).unwrap();
    let expected_parent = temp.path().join("src").to_string_lossy().into_owned();
    assert_eq!(grep.path.as_deref(), Some(expected_parent.as_str()));
    assert_eq!(grep.glob.as_deref(), Some("app.rs"));
    assert_eq!(find.path.as_deref(), Some(expected_parent.as_str()));
    assert_eq!(find.glob.as_deref(), Some("app.rs"));
}

#[test]
fn build_find_args_allows_glob_only_search() {
    let ctx = test_ctx(Path::new("/tmp/root"));
    let params = AgentGrepInput {
        mode: "find".to_string(),
        query: None,
        file: None,
        terms: None,
        regex: None,
        path: Some(".".to_string()),
        glob: Some("**/*release*".to_string()),
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: Some(25),
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: Some(true),
    };

    let args = build_find_args(&params, &ctx).expect("glob-only find should be valid");
    assert!(args.query_parts.is_empty());
    assert_eq!(args.path.as_deref(), Some("/tmp/root/."));
    assert_eq!(args.glob.as_deref(), Some("**/*release*"));
    assert_eq!(args.max_files, 25);
    assert!(args.paths_only);
}

#[test]
fn build_find_args_still_rejects_unscoped_empty_query() {
    let ctx = test_ctx(Path::new("/tmp/root"));
    let params = AgentGrepInput {
        mode: "find".to_string(),
        query: None,
        file: None,
        terms: None,
        regex: None,
        path: None,
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let error = build_find_args(&params, &ctx).unwrap_err();
    assert_eq!(
        error.to_string(),
        "agentgrep find requires 'query' unless path, glob, or type narrows the search"
    );
}

#[test]
fn build_smart_args_uses_terms() {
    let ctx = test_ctx(Path::new("/workspace"));
    let params = AgentGrepInput {
        mode: "smart".to_string(),
        query: None,
        file: None,
        terms: Some(vec![
            "subject:auth_status".to_string(),
            "relation:rendered".to_string(),
            "path:src/tui".to_string(),
        ]),
        regex: None,
        path: Some("repo".to_string()),
        glob: None,
        file_type: Some("rs".to_string()),
        hidden: None,
        no_ignore: None,
        max_files: Some(3),
        max_regions: Some(4),
        full_region: Some("auto".to_string()),
        debug_plan: Some(true),
        debug_score: Some(true),
        paths_only: None,
    };

    let (args, query) = build_smart_args_and_query(&params, &ctx, None).unwrap();
    assert_eq!(
        args.terms,
        vec!["subject:auth_status", "relation:rendered", "path:src/tui"]
    );
    assert_eq!(args.max_files, 3);
    assert_eq!(args.max_regions, 4);
    assert!(matches!(args.full_region, FullRegionMode::Auto));
    assert!(args.debug_plan);
    assert!(args.debug_score);
    assert_eq!(args.file_type.as_deref(), Some("rs"));
    assert_eq!(args.path.as_deref(), Some("/workspace/repo"));
    assert_eq!(query.subject, "auth_status");
    assert_eq!(query.relation.as_str(), "rendered");
    assert_eq!(query.path_hint.as_deref(), Some("src/tui"));
}

#[test]
fn build_smart_args_falls_back_to_query_terms() {
    let ctx = test_ctx(Path::new("/workspace"));
    let params = AgentGrepInput {
        mode: "smart".to_string(),
        query: Some(
            "subject:auth_status relation:rendered path:src/tui support:current".to_string(),
        ),
        file: None,
        terms: None,
        regex: None,
        path: Some("repo".to_string()),
        glob: None,
        file_type: Some("rs".to_string()),
        hidden: None,
        no_ignore: None,
        max_files: Some(3),
        max_regions: Some(4),
        full_region: Some("auto".to_string()),
        debug_plan: Some(true),
        debug_score: Some(true),
        paths_only: None,
    };

    let (args, _query) = build_smart_args_and_query(&params, &ctx, None).unwrap();
    assert_eq!(
        args.terms,
        vec![
            "subject:auth_status",
            "relation:rendered",
            "path:src/tui",
            "support:current"
        ]
    );
}

#[test]
fn build_args_for_trace_still_requires_terms() {
    let params = AgentGrepInput {
        mode: "trace".to_string(),
        query: Some("subject:auth_status relation:rendered".to_string()),
        file: None,
        terms: None,
        regex: None,
        path: None,
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let error = trace_or_smart_terms_owned(&params).unwrap_err();
    assert_eq!(
        error.to_string(),
        "agentgrep trace requires non-empty 'terms'"
    );
}

#[test]
fn agentgrep_definition_prefers_search_over_shell_commands() {
    let definition = AgentGrepTool::new().to_definition();
    assert!(
        definition
            .description
            .contains("Prefer this tool over shell commands")
    );
    assert!(definition.description.contains("Defaults to grep mode"));
}

#[test]
fn schema_only_advertises_common_public_fields() {
    let schema = AgentGrepTool::new().parameters_schema();
    let props = schema["properties"]
        .as_object()
        .expect("agentgrep schema should have properties");
    let required = schema["required"].as_array().cloned().unwrap_or_default();
    let mode_enum = props["mode"]["enum"]
        .as_array()
        .expect("agentgrep mode should expose enum values");

    assert!(
        !required.contains(&json!("mode")),
        "agentgrep mode should be optional because omitted mode defaults to grep"
    );
    assert!(props.contains_key("mode"));
    assert!(props.contains_key("query"));
    assert!(props.contains_key("file"));
    assert!(props.contains_key("terms"));
    assert!(props.contains_key("regex"));
    assert!(props.contains_key("path"));
    assert!(props.contains_key("glob"));
    assert!(props.contains_key("type"));
    assert!(props.contains_key("max_files"));
    assert!(props.contains_key("max_regions"));
    assert!(props.contains_key("paths_only"));
    assert_eq!(
        mode_enum,
        &vec![
            json!("grep"),
            json!("find"),
            json!("outline"),
            json!("trace")
        ]
    );
    assert!(!props.contains_key("hidden"));
    assert!(!props.contains_key("no_ignore"));
    assert!(!props.contains_key("full_region"));
    assert!(!props.contains_key("debug_plan"));
    assert!(!props.contains_key("debug_score"));
}

#[test]
fn input_defaults_missing_mode_to_grep() {
    let params: AgentGrepInput = serde_json::from_value(json!({
        "query": "auth_status",
        "path": "src"
    }))
    .expect("agentgrep input without mode should deserialize");

    assert_eq!(params.mode, "grep");
    assert_eq!(params.query.as_deref(), Some("auth_status"));
}

#[test]
fn build_outline_args_accepts_file_field() {
    let ctx = test_ctx(Path::new("/workspace"));
    let params = AgentGrepInput {
        mode: "outline".to_string(),
        query: None,
        file: Some("src/tool/agentgrep.rs".to_string()),
        terms: None,
        regex: None,
        path: Some("repo".to_string()),
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let args = build_outline_args(&params, &ctx, None).unwrap();
    assert_eq!(args.file, "src/tool/agentgrep.rs");
    assert_eq!(args.path.as_deref(), Some("/workspace/repo"));
}

#[test]
fn input_accepts_file_path_alias_for_file() {
    let params: AgentGrepInput = serde_json::from_value(json!({
        "mode": "outline",
        "file_path": "src/app.rs"
    }))
    .expect("agentgrep input with file_path should deserialize");

    assert_eq!(params.file.as_deref(), Some("src/app.rs"));
}

#[test]
fn build_outline_args_treats_file_valued_path_as_outline_target() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::write(temp.path().join("app.rs"), "fn main() {}\n").expect("write file");
    let ctx = test_ctx(temp.path());

    let params = AgentGrepInput {
        mode: "outline".to_string(),
        query: Some("fn".to_string()),
        file: None,
        terms: None,
        regex: None,
        path: Some("app.rs".to_string()),
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let args = build_outline_args(&params, &ctx, None).unwrap();
    assert_eq!(
        args.file,
        temp.path().join("app.rs").display().to_string(),
        "file-valued path should become the outline target instead of joining query onto it"
    );
    assert_eq!(args.path, None);
}

#[test]
fn build_outline_args_does_not_duplicate_file_valued_path_when_file_is_also_set() {
    let temp = tempfile::tempdir().expect("tempdir");
    let relative_file = "src/tool/todo.rs";
    let absolute_file = temp.path().join(relative_file);
    fs::create_dir_all(absolute_file.parent().expect("file parent")).expect("mkdir");
    fs::write(&absolute_file, "pub fn save_todos() {}\n").expect("write file");
    let ctx = test_ctx(temp.path());

    let params = AgentGrepInput {
        mode: "outline".to_string(),
        query: None,
        file: Some(relative_file.to_string()),
        terms: None,
        regex: None,
        path: Some(relative_file.to_string()),
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions: None,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    };

    let args = build_outline_args(&params, &ctx, None).unwrap();
    assert_eq!(args.file, absolute_file.display().to_string());
    assert_eq!(args.path, None);
}

#[test]
fn input_accepts_legacy_grep_param_aliases() {
    // Models sometimes call the removed native `grep` tool, which is now
    // aliased to agentgrep. Its `pattern`/`include` params must map to
    // agentgrep's `query`/`glob`.
    let input: AgentGrepInput = serde_json::from_value(serde_json::json!({
        "pattern": "fn main",
        "include": "*.rs",
        "path": "src"
    }))
    .expect("legacy grep params should deserialize");
    assert_eq!(input.query.as_deref(), Some("fn main"));
    assert_eq!(input.glob.as_deref(), Some("*.rs"));
    assert_eq!(input.path.as_deref(), Some("src"));
    assert_eq!(input.mode, "grep");
}
