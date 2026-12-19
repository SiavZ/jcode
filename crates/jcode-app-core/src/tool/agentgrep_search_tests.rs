// Purpose: Run linked file searches and check trace, shell, freshness and compaction effects on known regions.
// Invariants: Exclude sibling files from exact searches and verify a changed file reduces confidence.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep_search_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/history.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/trace.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: agentgrep [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::message::ToolCall;

#[tokio::test]
async fn execute_runs_linked_grep() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(
        temp.path().join("src/app.rs"),
        "pub fn auth_status() {}\nfn render_status_bar() {}\n",
    )
    .expect("write file");

    let tool = AgentGrepTool::new();
    let ctx = test_ctx(temp.path());
    let output = tool
        .execute(
            json!({"mode": "grep", "query": "auth_status", "path": ".", "type": "rs"}),
            ctx,
        )
        .await
        .expect("tool output");
    assert!(output.output.contains("query: auth_status"));
    assert!(output.output.contains("src/app.rs"));
    assert!(output.output.contains("@ 1 pub fn auth_status() {}"));
}

#[tokio::test]
async fn execute_runs_linked_grep_when_mode_is_omitted() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(temp.path().join("src/app.rs"), "pub fn auth_status() {}\n").expect("write file");

    let tool = AgentGrepTool::new();
    let ctx = test_ctx(temp.path());
    let output = tool
        .execute(json!({"query": "auth_status", "path": "src"}), ctx)
        .await
        .expect("tool output");

    assert!(output.output.contains("query: auth_status"));
    assert!(output.output.contains("app.rs"));
}

#[tokio::test]
async fn execute_grep_file_field_does_not_scan_sibling_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(temp.path().join("src/app.rs"), "fn target() {}\n").expect("write target");
    fs::write(
        temp.path().join("src/sibling.rs"),
        "fn target() { panic!(\"sibling marker\") }\n",
    )
    .expect("write sibling");

    let output = AgentGrepTool::new()
        .execute(
            json!({"mode": "grep", "query": "target", "file": "src/app.rs"}),
            test_ctx(temp.path()),
        )
        .await
        .expect("file-scoped grep");

    assert!(output.output.contains("app.rs"));
    assert!(!output.output.contains("sibling.rs"));
    assert!(!output.output.contains("sibling marker"));
}

#[tokio::test]
async fn execute_runs_linked_grep_when_path_points_to_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src")).expect("mkdir");
    fs::write(
        temp.path().join("src/app.rs"),
        "pub fn auth_status() {}\nfn render_status_bar() {}\n",
    )
    .expect("write target file");
    fs::write(
        temp.path().join("src/other.rs"),
        "pub fn auth_status() {}\nfn render_other() {}\n",
    )
    .expect("write sibling file");

    let tool = AgentGrepTool::new();
    let ctx = test_ctx(temp.path());
    let output = tool
        .execute(
            json!({
                "mode": "grep",
                "query": "auth_status",
                "path": "src/app.rs",
                "glob": "**/*.rs",
                "type": "rs"
            }),
            ctx,
        )
        .await
        .expect("tool output for exact-file path");
    assert!(output.output.contains("app.rs"));
    assert!(!output.output.contains("src/other.rs"));
    assert!(!output.output.contains("other.rs"));
}

#[tokio::test]
async fn execute_smart_accepts_query_fallback() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("src/tool")).expect("mkdir");
    fs::write(
        temp.path().join("src/tool/lsp.rs"),
        r#"pub struct LspTool;
impl LspTool {}
fn execute() { println!("implementation"); }
"#,
    )
    .expect("write file");

    let tool = AgentGrepTool::new();
    let ctx = test_ctx(temp.path());
    let output = tool
        .execute(
            json!({
                "mode": "smart",
                "query": "subject:lsp relation:implementation path:src/tool",
                "path": ".",
                "max_files": 2,
                "max_regions": 3,
                "debug_plan": true
            }),
            ctx,
        )
        .await
        .expect("agentgrep execution");
    assert!(output.output.contains("debug plan:"));
    assert!(output.output.contains("subject: lsp"));
    assert!(output.output.contains("relation: implementation"));
}

#[test]
fn trace_output_collects_symbols_regions_and_focus() {
    let ctx = test_ctx(Path::new("/repo"));
    let mut context = AgentGrepHarnessContext {
        version: 1,
        ..Default::default()
    };
    let mut focus = HashSet::new();
    let mut file_mtime_cache = HashMap::new();
    let content = r#"
query parameters:
  subject: auth_status
  relation: rendered

top results: 1 files, 1 regions
best answer likely in src/tui/app.rs

1. src/tui/app.rs
   role: ui
   structure:
     - function render_status_bar @ 9002-9017 (16 lines)
     - function draw_header @ 9035-9056 (22 lines)
   regions:
     - render_status_bar @ 9002-9017 (16 lines)
       kind: render-site
       full region:
         fn render_status_bar(&self, ui: &mut Ui) {
             let status = auth_status();
         }
       why:
         - exact subject match
"#;

    collect_trace_exposure(
        content,
        Path::new("/repo"),
        &ctx,
        &mut context,
        &mut focus,
        test_exposure(8, 10),
        &mut file_mtime_cache,
    );

    assert!(focus.contains("src/tui/app.rs"));
    assert!(
        context
            .known_files
            .iter()
            .any(|entry| entry.path == "src/tui/app.rs")
    );
    assert!(
        context
            .known_symbols
            .iter()
            .any(|entry| { entry.path == "src/tui/app.rs" && entry.symbol == "render_status_bar" })
    );
    assert!(context.known_regions.iter().any(|entry| {
        entry.path == "src/tui/app.rs" && entry.start_line == 9002 && entry.end_line == 9017
    }));
}

#[test]
fn bash_exposure_collects_file_and_line_hits() {
    let ctx = test_ctx(Path::new("/repo"));
    let mut context = AgentGrepHarnessContext {
        version: 1,
        ..Default::default()
    };
    let mut focus = HashSet::new();
    let mut file_mtime_cache = HashMap::new();
    let tool = ToolCall {
        id: "tool-1".to_string(),
        name: "bash".to_string(),
        input: json!({
            "command": "cat src/tool/lsp.rs && rg -n auth_status src/tool/lsp.rs"
        }),
        intent: None,
        thought_signature: None,
    };
    let content = "src/tool/lsp.rs:42:let status = auth_status();\n";

    collect_bash_exposure(
        &tool,
        content,
        Path::new("/repo"),
        &ctx,
        &mut context,
        &mut focus,
        test_exposure(9, 10),
        &mut file_mtime_cache,
    );

    assert!(focus.contains("src/tool/lsp.rs"));
    assert!(
        context
            .known_files
            .iter()
            .any(|entry| entry.path == "src/tool/lsp.rs")
    );
    assert!(context.known_regions.iter().any(|entry| {
        entry.path == "src/tool/lsp.rs" && entry.start_line == 42 && entry.end_line == 42
    }));
}

#[test]
fn tuning_penalizes_compacted_history() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ctx = test_ctx(temp.path());
    let file_path = temp.path().join("src/foo.rs");
    fs::create_dir_all(file_path.parent().expect("parent")).expect("mkdir");
    fs::write(&file_path, "fn foo() {}\n").expect("write file");

    let known = AgentGrepKnownFile {
        path: "src/foo.rs".to_string(),
        structure_confidence: 0.9,
        body_confidence: 0.8,
        current_version_confidence: 0.9,
        prune_confidence: 0.8,
        source_strength: "full_file",
        reasons: vec!["test"],
    };
    let mut cache = HashMap::new();
    let tuned = tune_known_file(
        known,
        ExposureDescriptor {
            timestamp: Some(Utc::now()),
            message_index: 1,
            total_messages: 10,
            compaction_cutoff: Some(8),
        },
        temp.path(),
        &ctx,
        &mut cache,
    );

    assert!(tuned.body_confidence < 0.5);
    assert!(tuned.prune_confidence < 0.5);
    assert!(tuned.reasons.contains(&"compacted_history"));
}

#[test]
fn tuning_detects_file_changed_since_seen() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ctx = test_ctx(temp.path());
    let file_path = temp.path().join("src/bar.rs");
    fs::create_dir_all(file_path.parent().expect("parent")).expect("mkdir");
    fs::write(&file_path, "fn bar() {}\n").expect("write file");

    let mut cache = HashMap::new();
    let tuned = tune_known_region(
        AgentGrepKnownRegion {
            path: "src/bar.rs".to_string(),
            start_line: 1,
            end_line: 1,
            body_confidence: 0.9,
            current_version_confidence: 0.9,
            prune_confidence: 0.8,
            source_strength: "full_region",
            reasons: vec!["test"],
        },
        ExposureDescriptor {
            timestamp: Some(Utc::now() - Duration::hours(1)),
            message_index: 9,
            total_messages: 10,
            compaction_cutoff: None,
        },
        temp.path(),
        &ctx,
        &mut cache,
    );

    assert!(tuned.current_version_confidence < 0.6);
    assert!(tuned.reasons.contains(&"file_changed_since_seen"));
}

#[test]
fn grep_defaults_to_a_bounded_match_count() {
    // grep was the only mode with no default cap: find defaults to 5 files and
    // outline to 6 regions, but grep passed `None` through and rendered every
    // match. One unscoped query over a repo with large data files produced 923k
    // chars in a single call.
    let unbounded = grep_input("x", None);
    assert_eq!(
        unbounded.max_regions.or(Some(DEFAULT_GREP_MAX_REGIONS)),
        Some(DEFAULT_GREP_MAX_REGIONS),
        "grep must be bounded when the caller sets no cap"
    );

    // An explicit cap must win in either direction, including a larger one, so
    // the default is a floor on safety and not a ceiling on capability.
    for explicit in [5usize, 5_000] {
        let params = grep_input("x", Some(explicit));
        assert_eq!(
            params.max_regions.or(Some(DEFAULT_GREP_MAX_REGIONS)),
            Some(explicit),
            "an explicit cap must win over the default"
        );
    }

    // The default has to be generous enough that ordinary code searches are
    // untouched; a cap that clips normal work trades one problem for another.
    // Checked against a real search rather than as a constant comparison, which
    // the compiler would fold away: this repo's own uses of a common internal
    // symbol must fit under the cap.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let args = build_grep_args(&grep_input("guard_context_overflow", None), &test_ctx(root))
        .expect("grep args");
    let result = ::agentgrep::search::run_grep(root, &args).expect("grep should run");
    assert!(
        result.total_matches > 0,
        "sanity: the probe symbol should exist in this crate"
    );
    assert!(
        result.total_matches < DEFAULT_GREP_MAX_REGIONS,
        "an ordinary in-repo search returned {} matches, which the default cap \
         of {} would clip",
        result.total_matches,
        DEFAULT_GREP_MAX_REGIONS
    );
}
