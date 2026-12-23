// Purpose: Exercise journal hits, metadata, current-session exclusion, token overlap and opt-in tool details.
// Invariants: Restore the temporary home across panics and keep the real-corpus benchmark opt-in.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use crate::message::{ContentBlock, Role};
use crate::session::{Session, StoredDisplayRole};
use chrono::Duration;
use serde_json::json;
use std::path::Path;
use std::time::Instant;

fn with_temp_home<T>(f: impl FnOnce(&Path) -> T) -> T {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let previous_home = jcode_env::var("JCODE_HOME").ok();
    crate::env::set_var("JCODE_HOME", temp.path());
    std::fs::create_dir_all(temp.path().join("sessions")).expect("create sessions dir");

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(temp.path())));

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }

    result.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

fn text(text: &str) -> ContentBlock {
    ContentBlock::Text {
        text: text.to_string(),
        cache_control: None,
    }
}

fn save_test_session(id: &str, messages: Vec<(Role, Vec<ContentBlock>)>) -> Session {
    let mut session = Session::create_with_id(id.to_string(), None, None);
    session.short_name = Some(format!("short-{id}"));
    session.working_dir = Some("/tmp/project".to_string());
    for (role, content) in messages {
        session.add_message(role, content);
    }
    session.save().expect("save test session");
    session
}

fn run_report(home: &Path, query: &str, options: &SearchOptions) -> SearchReport {
    search_sessions_blocking(
        &home.join("sessions"),
        &QueryProfile::new(query),
        options,
        "test-log-session",
    )
    .expect("search succeeds")
}

fn run_search(home: &Path, query: &str, options: &SearchOptions) -> Vec<SearchResult> {
    run_report(home, query, options).results
}

#[test]
fn token_overlap_matches_when_exact_phrase_is_absent() {
    with_temp_home(|home| {
        save_test_session(
            "airpods-session",
            vec![(
                Role::Assistant,
                vec![text(
                    "Try reconnecting your AirPods after the Bluetooth audio drops.",
                )],
            )],
        );

        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "airpods reconnect bluetooth", &options);

        assert!(!results.is_empty(), "expected token-overlap match");
        assert!(results[0].snippet.to_lowercase().contains("airpods"));
        assert_eq!(results[0].kind, SearchResultKind::Message);
        assert_eq!(results[0].message_index, Some(0));
    });
}

#[test]
fn tool_use_input_is_hidden_by_default_and_searchable_when_requested() {
    with_temp_home(|home| {
        save_test_session(
            "tool-session",
            vec![(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "tool-1".to_string(),
                    name: "websearch".to_string(),
                    input: json!({
                        "query": "best time post hackernews visibility upvotes"
                    }),
                    thought_signature: None,
                }],
            )],
        );

        let options = SearchOptions::for_test("current-session");
        let hidden_results = run_search(home, "hackernews visibility upvotes", &options);
        assert!(
            hidden_results.is_empty(),
            "tool-only messages should be hidden by default"
        );

        let mut options = SearchOptions::for_test("current-session");
        options.include_tools = true;
        let results = run_search(home, "hackernews visibility upvotes", &options);
        assert!(!results.is_empty(), "expected tool input match");
        assert!(results[0].snippet.to_lowercase().contains("hackernews"));
    });
}

#[test]
fn tool_intents_are_searchable_by_default_without_raw_arguments() {
    with_temp_home(|home| {
        save_test_session(
            "todo-intent-session",
            vec![(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "todo-1".to_string(),
                    name: "todo".to_string(),
                    input: json!({
                        "intent": "Investigate marmalade synchronization",
                        "plan": {"user_intention": "hiddenrawneedle"}
                    }),
                    thought_signature: None,
                }],
            )],
        );
        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "marmalade synchronization", &options);
        assert_eq!(results.len(), 1);
        assert!(results[0].snippet.contains("marmalade"));
        assert!(!results[0].snippet.contains("hiddenrawneedle"));
        assert!(run_search(home, "hiddenrawneedle", &options).is_empty());
    });
}

#[test]
fn todo_task_names_and_descriptions_are_searchable_by_default() {
    with_temp_home(|home| {
        let inputs = [
            json!({"phases": [{"lanes": [{"items": [{"name": "plannameprobe", "description": "plandescriptionprobe", "priority": "hiddenpriorityprobe"}]}]}]}),
            json!({"add": [{"name": "addnameprobe", "description": "adddescriptionprobe"}]}),
            json!({"update": [{"name": "updatenameprobe", "rename_to": "renamednameprobe", "description": "updatedescriptionprobe"}]}),
        ];
        save_test_session(
            "todo-tasks-session",
            inputs
                .into_iter()
                .enumerate()
                .map(|(i, input)| {
                    (
                        Role::Assistant,
                        vec![ContentBlock::ToolUse {
                            id: format!("todo-{i}"),
                            name: "todo".to_string(),
                            input,
                            thought_signature: None,
                        }],
                    )
                })
                .collect(),
        );
        let options = SearchOptions::for_test("current-session");
        for query in [
            "plannameprobe",
            "plandescriptionprobe",
            "addnameprobe",
            "adddescriptionprobe",
            "updatenameprobe",
            "renamednameprobe",
            "updatedescriptionprobe",
        ] {
            let results = run_search(home, query, &options);
            assert_eq!(results.len(), 1, "expected default match for {query}");
            assert!(results[0].snippet.contains(query));
        }
        assert!(run_search(home, "hiddenpriorityprobe", &options).is_empty());
        let mut raw_options = options;
        raw_options.include_tools = true;
        assert_eq!(
            run_search(home, "hiddenpriorityprobe", &raw_options).len(),
            1
        );
    });
}

#[test]
fn journal_entries_are_searchable() {
    with_temp_home(|home| {
        let mut session = Session::create_with_id("journal-session".to_string(), None, None);
        session.short_name = Some("journal-test".to_string());
        session.working_dir = Some("/tmp/project".to_string());
        session.add_message(Role::User, vec![text("snapshot-only baseline message")]);
        session.save().expect("save snapshot");
        session.add_message(
            Role::Assistant,
            vec![text(
                "journal-only-needle appears after the snapshot checkpoint",
            )],
        );
        session.save().expect("append journal entry");

        let snapshot = std::fs::read_to_string(home.join("sessions/journal-session.json"))
            .expect("read snapshot");
        assert!(
            !snapshot.contains("journal-only-needle"),
            "test should prove the hit lives only in the journal"
        );

        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "journal-only-needle", &options);
        assert!(!results.is_empty(), "expected journal-backed match");
        assert_eq!(results[0].message_index, Some(1));
    });
}

#[test]
fn empty_sessions_dir_returns_no_results_instead_of_panicking() {
    with_temp_home(|home| {
        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "anything distinctive", &options);
        assert!(results.is_empty());
    });
}

#[test]
fn timestamped_session_collection_respects_recent_limit_without_mtime_stat() {
    with_temp_home(|home| {
        save_test_session(
            "session_1760000000000_old",
            vec![(Role::User, vec![text("old-needle")])],
        );
        save_test_session(
            "session_1760000001000_mid",
            vec![(Role::User, vec![text("mid-needle")])],
        );
        save_test_session(
            "session_1760000002000_new",
            vec![(Role::User, vec![text("new-needle")])],
        );

        let collection = collect_session_files(&home.join("sessions"), 2).expect("collect files");
        assert!(collection.truncated);
        let ids = collection
            .files
            .iter()
            .map(|candidate| candidate.session_id_hint.as_str())
            .collect::<Vec<_>>();

        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"session_1760000002000_new"));
        assert!(ids.contains(&"session_1760000001000_mid"));
        assert!(!ids.contains(&"session_1760000000000_old"));
    });
}

#[test]
#[ignore = "local performance benchmark over the real ~/.jcode session corpus"]
fn bench_real_session_search_corpus() {
    if jcode_env::var("JCODE_SESSION_SEARCH_BENCH_REAL")
        .ok()
        .as_deref()
        != Some("1")
    {
        eprintln!("set JCODE_SESSION_SEARCH_BENCH_REAL=1 to run against the real session corpus");
        return;
    }

    let sessions_dir = crate::storage::jcode_dir()
        .expect("jcode dir")
        .join("sessions");
    let mut options = SearchOptions::for_test("benchmark-current-session");
    options.include_external = false;
    options.max_scan_sessions = 1000;

    for query in ["session_search", "optimization", "nonexistentneedle123"] {
        let start = Instant::now();
        let report = search_sessions_blocking(
            &sessions_dir,
            &QueryProfile::new(query),
            &options,
            "benchmark-log-session",
        )
        .expect("search succeeds");
        eprintln!(
            "BENCH query={query} elapsed_ms={} scanned={} candidates={} results={} truncated={}",
            start.elapsed().as_millis(),
            report.scanned_jcode_sessions,
            report.candidate_jcode_sessions,
            report.results.len(),
            report.truncated
        );
    }

    // Repeat with external sources included; on real machines the external
    // stores (codex/claude/etc.) are the dominant IO cost.
    options.include_external = true;
    for query in ["session_search", "nonexistentneedle123"] {
        let start = Instant::now();
        let report = search_sessions_blocking(
            &sessions_dir,
            &QueryProfile::new(query),
            &options,
            "benchmark-log-session",
        )
        .expect("search succeeds");
        eprintln!(
            "BENCH_EXTERNAL query={query} elapsed_ms={} scanned_jcode={} scanned_external={} sources={:?} results={} truncated={}",
            start.elapsed().as_millis(),
            report.scanned_jcode_sessions,
            report.scanned_external_sessions,
            report.external_sources,
            report.results.len(),
            report.truncated
        );
    }
}

#[test]
fn stop_word_only_query_is_not_actionable() {
    with_temp_home(|home| {
        save_test_session(
            "generic-session",
            vec![(
                Role::User,
                vec![text("This message should never be returned.")],
            )],
        );

        let query = QueryProfile::new("the and of");
        assert!(!query.is_actionable());

        let options = SearchOptions::for_test("current-session");
        let results =
            search_sessions_blocking(&home.join("sessions"), &query, &options, "test-log-session")
                .expect("search succeeds");
        assert!(results.results.is_empty());
    });
}

#[test]
fn current_session_is_excluded_by_default_but_can_be_included() {
    with_temp_home(|home| {
        save_test_session(
            "current-session",
            vec![(Role::User, vec![text("current-only-needle")])],
        );

        let options = SearchOptions::for_test("current-session");
        assert!(run_search(home, "current-only-needle", &options).is_empty());

        let mut options = SearchOptions::for_test("current-session");
        options.include_current = true;
        let results = run_search(home, "current-only-needle", &options);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].session_id, "current-session");
    });
}

#[test]
fn metadata_is_searchable_and_returned_with_locator() {
    with_temp_home(|home| {
        let mut session = save_test_session(
            "metadata-session",
            vec![(Role::User, vec![text("ordinary content without the label")])],
        );
        session.short_name = Some("pegasus".to_string());
        session.title = Some("Saved architecture discussion".to_string());
        session.save_label = Some("project-pegasus".to_string());
        session.save().expect("save metadata update");

        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "project-pegasus", &options);
        assert!(!results.is_empty(), "metadata should be searchable");
        assert_eq!(results[0].kind, SearchResultKind::Metadata);
        assert_eq!(results[0].message_index, None);
        assert!(results[0].snippet.contains("Save label: project-pegasus"));
    });
}

#[test]
fn session_search_prefers_todo_plan_title_over_prompt_title() {
    with_temp_home(|home| {
        let mut session = save_test_session(
            "todo-title-session",
            vec![(
                Role::User,
                vec![text("tel lme baotu os architecutre unique-needle-xyz")],
            )],
        );
        session.save().expect("save session");
        assert!(
            session
                .title
                .as_deref()
                .is_some_and(|t| t.contains("tel lme baotu")),
            "expected prompt fallback title"
        );

        let plan = crate::todo::TodoPlan {
            title: Some("Bootstrap rust-kernel Repository".to_string()),
            user_intention: Some("Scaffold a Rust framekernel".to_string()),
            ..Default::default()
        };
        crate::todo::save_plan(&session.id, &plan).expect("save todo plan");

        let options = SearchOptions::for_test("current-session");
        let results = run_search(home, "unique-needle-xyz", &options);
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].title.as_deref(),
            Some("Bootstrap rust-kernel Repository")
        );

        // Metadata hits should render the todo plan title as Title:.
        let meta_results = run_search(home, "todo-title-session", &options);
        assert!(
            meta_results
                .iter()
                .any(|r| r.kind == SearchResultKind::Metadata
                    && r.title.as_deref() == Some("Bootstrap rust-kernel Repository")
                    && r.snippet
                        .contains("Title: Bootstrap rust-kernel Repository")),
            "expected todo plan title in metadata snippet"
        );

        // Explicit custom_title still takes precedence over todo plan title.
        session.custom_title = Some("Explicit Custom Name".to_string());
        session.save().expect("save custom title");
        let custom_results = run_search(home, "unique-needle-xyz", &options);
        assert_eq!(
            custom_results[0].title.as_deref(),
            Some("Explicit Custom Name")
        );
    });
}
