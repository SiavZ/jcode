// Purpose: Exercise public OpenCode searches across restored files, duplicate histories and SQLite records.
// Invariants: Prefer database copies, apply the cap to distinct sessions by stored recency and load only matching histories.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_part_03_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
fn run_opencode_public_search(fixture: OpenCodePublicFixture) -> String {
    with_temp_home(|home| {
        match fixture {
            OpenCodePublicFixture::Restored => {
                // cap=2 used to produce an mtime window of 18. This fixture is
                // deliberately larger, so the stored-newest file lies outside it.
                for i in 0..19 {
                    write_opencode_public_metadata(
                        home,
                        &format!("old-{i:02}.json"),
                        &format!("ses_old_{i:02}"),
                        "recallneedle copied-old",
                        1_000 + i,
                    );
                }
                write_opencode_public_metadata(
                    home,
                    "restored.json",
                    "ses_restored",
                    "recallneedle restored-newest",
                    9_000,
                );
            }
            OpenCodePublicFixture::Duplicates | OpenCodePublicFixture::EqualTimeCopies => {
                let equal_time = matches!(fixture, OpenCodePublicFixture::EqualTimeCopies);
                // Insert the rejected copy first so normal directory traversal
                // also exercises replacement, not only first-entry selection.
                write_opencode_public_metadata(
                    home,
                    if equal_time {
                        "z-copy.json"
                    } else {
                        "a-copy.json"
                    },
                    "ses_copied",
                    "recallneedle rejected-copy",
                    if equal_time { 4_000 } else { 3_000 },
                );
                write_opencode_public_metadata(
                    home,
                    if equal_time {
                        "a-copy.json"
                    } else {
                        "z-copy.json"
                    },
                    "ses_copied",
                    "recallneedle selected-copy",
                    4_000,
                );
                write_opencode_public_metadata(
                    home,
                    "distinct.json",
                    "ses_distinct",
                    "recallneedle distinct",
                    2_000,
                );
            }
            OpenCodePublicFixture::DatabasePrecedence => {
                let f = opencode_db_fixture(home);
                f.session(
                    "ses_shared",
                    None,
                    "recallneedle database-authoritative",
                    "/tmp/c",
                    "p",
                    "m",
                    1_000,
                    None,
                );
                drop(f);
                write_opencode_public_metadata(
                    home,
                    "shared.json",
                    "ses_shared",
                    "recallneedle rejected-legacy",
                    9_000,
                );
                write_opencode_public_metadata(
                    home,
                    "distinct.json",
                    "ses_distinct",
                    "recallneedle distinct",
                    2_000,
                );
            }
        }

        let ctx = ToolContext {
            session_id: "public-search-current".to_string(),
            message_id: "public-search-message".to_string(),
            tool_call_id: "public-search-call".to_string(),
            working_dir: Some(home.to_path_buf()),
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: crate::tool::ToolExecutionMode::Direct,
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(SessionSearchTool::new().execute(
                json!({
                    "query": "recallneedle",
                    "source": "opencode",
                    "role": "metadata",
                    "max_scan_sessions": 2,
                    "limit": 10
                }),
                ctx,
            ))
            .expect("public session_search should succeed")
            .output
    })
}

#[test]
fn public_opencode_search_keeps_restored_stored_newest_beyond_mtime_window() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Restored);
    assert!(
        output.contains("- Session ID: `opencode:ses_restored`"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_reports_two_selected_sessions_from_twenty_metadata_files() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Restored);
    assert!(
        output.contains("2 external sessions from opencode; scan truncated"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_duplicate_copies_do_not_displace_distinct_session() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Duplicates);
    assert!(
        output.contains("- Session ID: `opencode:ses_distinct`"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_duplicate_copies_consume_one_result_slot() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Duplicates);
    assert_eq!(
        output
            .matches("- Session ID: `opencode:ses_copied`")
            .count(),
        1,
        "{output}"
    );
}

#[test]
fn public_opencode_search_duplicate_copies_do_not_report_false_truncation() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Duplicates);
    assert!(!output.contains("scan truncated"), "{output}");
}

#[test]
fn public_opencode_search_duplicate_copies_report_two_unique_scanned_sessions() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Duplicates);
    assert!(
        output.contains("2 external sessions from opencode._"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_chooses_newest_stored_update_for_duplicate_id() {
    let output = run_opencode_public_search(OpenCodePublicFixture::Duplicates);
    assert!(!output.contains("rejected-copy"), "{output}");
}

#[test]
fn public_opencode_search_equal_time_copies_choose_lexically_first_path() {
    let output = run_opencode_public_search(OpenCodePublicFixture::EqualTimeCopies);
    assert!(
        output.contains("- Title: recallneedle selected-copy"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_database_wins_over_newer_legacy_copy() {
    let output = run_opencode_public_search(OpenCodePublicFixture::DatabasePrecedence);
    assert!(
        output.contains("- Title: recallneedle database-authoritative"),
        "{output}"
    );
}

#[test]
fn public_opencode_search_database_duplicate_does_not_consume_extra_scan_slot() {
    let output = run_opencode_public_search(OpenCodePublicFixture::DatabasePrecedence);
    assert!(
        output.contains("2 external sessions from opencode._"),
        "{output}"
    );
}

#[test]
fn opencode_sqlite_search_preserves_unicode_case_matches() {
    with_temp_home(|home| {
        let f = opencode_db_fixture(home);
        f.session(
            "ses_unicode",
            None,
            "Chat",
            "/tmp/c",
            "p",
            "m",
            3_000_000,
            None,
        )
        .message("ses_unicode", "msg_unicode", "user", 100)
        .text(
            "ses_unicode",
            "msg_unicode",
            "prt_unicode",
            "Kubernetes deployment",
        );
        drop(f);
        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("opencode".to_string());
        for include_tools in [false, true] {
            options.include_tools = include_tools;
            let results = run_search(home, "kubernetes deployment", &options);
            assert!(
                results
                    .iter()
                    .any(|r| r.message_id.as_deref() == Some("msg_unicode")),
                "Unicode case match must reach integrated search results"
            );
        }
    });
}

#[test]
fn opencode_sources_rank_stored_updates_before_applying_scan_cap() {
    with_temp_home(|home| {
        let f = opencode_db_fixture(home);
        f.session("ses_db", None, "Chat", "/tmp/c", "p", "m", 3_000_000, None)
            .message("ses_db", "msg_db", "user", 100)
            .text("ses_db", "msg_db", "prt_db", "recency-needle");
        drop(f);
        let legacy = home.join("external/.local/share/opencode/storage/session/proj");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("ses_old.json"), json!({"id": "ses_old", "title": "Old copied file", "time": {"created": 1, "updated": 2_000_000}}).to_string()).unwrap();
        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("opencode".to_string());
        options.max_scan_sessions = 1;
        let report = run_report(home, "recency-needle", &options);
        assert!(report.truncated);
        assert_eq!(report.scanned_external_sessions, 1);
        assert!(
            report
                .results
                .iter()
                .any(|r| r.session_id == "opencode:ses_db"),
            "A copied old JSON file must not displace the newer database session"
        );

        // The legacy-only preselection must also use stored update time, not mtime.
        let newest = legacy.join("ses_newest.json");
        std::fs::write(&newest, json!({"id": "ses_newest", "title": "recency-needle", "time": {"created": 1, "updated": 4_000_000}}).to_string()).unwrap();
        std::fs::File::open(&newest)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1)),
            )
            .unwrap();
        let results = run_search(home, "recency-needle", &options);
        assert!(
            results
                .iter()
                .any(|r| r.session_id == "opencode:ses_newest"),
            "Stored timestamps must determine selection even within the legacy store"
        );
        assert!(!results.iter().any(|r| r.session_id == "opencode:ses_db"));
    });
}

#[test]
fn opencode_sqlite_tool_output_is_searchable_with_include_tools() {
    with_temp_home(|home| {
        let f = opencode_db_fixture(home);
        f.session(
            "ses_tool", None, "Tool run", "/tmp/t", "p", "m", 3_000_000, None,
        )
        .message("ses_tool", "msg_t", "assistant", 100)
        .text("ses_tool", "msg_t", "prt_t0", "running a command")
        .part(
            "ses_tool",
            "msg_t",
            "prt_t1",
            json!({"type": "tool", "tool": "bash", "state": {
                    "input": {"command": "ls toolinputneedle"},
                    "output": "zebraquartz-output-needle"}}),
        )
        .part(
            "ses_tool",
            "msg_t",
            "prt_t2",
            json!({"type": "reasoning", "text": "reasonneedle pondering"}),
        );
        drop(f);
        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("opencode".to_string());
        for query in [
            "zebraquartz-output-needle",
            "toolinputneedle",
            "reasonneedle",
        ] {
            options.include_tools = false;
            assert!(
                run_search(home, query, &options).is_empty(),
                "{query} must not match without include_tools"
            );
            options.include_tools = true;
            let results = run_search(home, query, &options);
            assert!(
                results
                    .iter()
                    .any(|r| r.message_id.as_deref() == Some("msg_t")),
                "{query} must match inside tool/reasoning parts with include_tools"
            );
        }
    });
}

#[test]
fn opencode_sqlite_search_loads_only_matching_histories() {
    with_temp_home(|home| {
        let f = opencode_db_fixture(home);
        for i in 0..12 {
            let id = format!("ses_{i:02}");
            let msg = format!("msg_{i:02}");
            let text = if i == 7 {
                "the Unique-Needle lives here".to_string()
            } else {
                format!("ordinary chatter number {i}")
            };
            f.session(&id, None, "Chat", "/tmp/c", "p", "m", 3_000_000 + i, None)
                .message(&id, &msg, "user", 100)
                .text(&id, &msg, &format!("prt_{i:02}"), &text);
        }
        // Only a tool part matches: must not load without include_tools.
        f.part(
            "ses_03",
            "msg_03",
            "prt_03t",
            json!({"type": "tool", "state": {"output": "unique-needle in tool"}}),
        );
        drop(f);
        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("opencode".to_string());
        OPENCODE_DB_LOADS.with(|loads| loads.set(0));
        let results = run_search(home, "unique-needle", &options);
        assert!(results.iter().any(|r| r.session_id == "opencode:ses_07"));
        assert_eq!(OPENCODE_DB_LOADS.with(|loads| loads.get()), 1);

        OPENCODE_DB_LOADS.with(|loads| loads.set(0));
        assert!(run_search(home, "nothing-matches-this", &options).is_empty());
        assert_eq!(OPENCODE_DB_LOADS.with(|loads| loads.get()), 0);

        options.include_tools = true;
        OPENCODE_DB_LOADS.with(|loads| loads.set(0));
        run_search(home, "unique-needle", &options);
        assert_eq!(OPENCODE_DB_LOADS.with(|loads| loads.get()), 2);
    });
}
