// Purpose: Check grouped hits, context, locators, date and role filters and imported Codex, Cursor and OpenCode sessions.
// Invariants: Hide system reminders by default and find external matches even without a local sessions directory.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
#[test]
fn system_reminders_are_hidden_by_default_and_opt_in_searchable() {
    with_temp_home(|home| {
        let mut session = Session::create_with_id("system-session".to_string(), None, None);
        session.working_dir = Some("/tmp/project".to_string());
        session.add_message(
            Role::User,
            vec![text(
                "<system-reminder>\nsecret-system-needle\n</system-reminder>",
            )],
        );
        session.add_message_with_display_role(
            Role::Assistant,
            vec![text("display-role-needle")],
            Some(StoredDisplayRole::System),
        );
        // Only hidden messages here, so bypass the untouched-session gate
        // (783c979a0) to exercise search over persisted hidden content.
        session.save_prepared().expect("save system session");

        let options = SearchOptions::for_test("current-session");
        assert!(run_search(home, "secret-system-needle", &options).is_empty());
        assert!(run_search(home, "display-role-needle", &options).is_empty());

        let mut options = SearchOptions::for_test("current-session");
        options.include_system = true;
        assert!(!run_search(home, "secret-system-needle", &options).is_empty());
        assert!(!run_search(home, "display-role-needle", &options).is_empty());
    });
}

#[test]
fn working_dir_filter_is_case_insensitive_and_prefix_based() {
    with_temp_home(|home| {
        let mut session = save_test_session(
            "dir-session",
            vec![(Role::Assistant, vec![text("directory-filter-needle")])],
        );
        session.working_dir = Some("/tmp/Project/Subdir".to_string());
        session.save().expect("save working dir update");

        let mut options = SearchOptions::for_test("current-session");
        options.working_dir_filter = Some("/TMP/project".to_string());
        let results = run_search(home, "directory-filter-needle", &options);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].session_id, "dir-session");
    });
}

#[test]
fn results_are_grouped_by_session_by_default() {
    with_temp_home(|home| {
        save_test_session(
            "many-hit-session",
            vec![
                (Role::User, vec![text("duplicate-needle alpha")]),
                (Role::Assistant, vec![text("duplicate-needle beta")]),
            ],
        );
        save_test_session(
            "single-hit-session",
            vec![(Role::User, vec![text("duplicate-needle gamma")])],
        );

        let mut options = SearchOptions::for_test("current-session");
        options.limit = 10;
        let results = run_search(home, "duplicate-needle", &options);
        let many_count = results
            .iter()
            .filter(|result| result.session_id == "many-hit-session")
            .count();
        assert_eq!(many_count, 1, "default max_per_session should be 1");
        assert_eq!(results.len(), 2);
    });
}

#[test]
fn formatter_emits_stable_locators_and_safe_code_fences() {
    with_temp_home(|home| {
        save_test_session(
            "format-session",
            vec![(
                Role::Assistant,
                vec![text("format-needle with a markdown fence ``` inside")],
            )],
        );

        let options = SearchOptions::for_test("current-session");
        let report = run_report(home, "format-needle", &options);
        let output = format_results("format-needle", &report, &options);
        assert!(output.contains("Session ID: `format-session`"));
        assert!(output.contains("Match: message #1"));
        assert!(
            output.contains("````text"),
            "fence should grow when snippet contains ```"
        );
    });
}

#[test]
fn filters_cover_role_provider_model_flags_and_dates() {
    with_temp_home(|home| {
        let mut session = save_test_session(
            "filter-session",
            vec![
                (Role::User, vec![text("filterable-needle from the user")]),
                (
                    Role::Assistant,
                    vec![text("filterable-needle from the assistant")],
                ),
            ],
        );
        session.provider_key = Some("anthropic".to_string());
        session.model = Some("claude-sonnet-4".to_string());
        session.saved = true;
        session.is_debug = true;
        session.is_canary = true;
        session.save().expect("save filter metadata");

        let mut options = SearchOptions::for_test("current-session");
        options.limit = 10;
        options.max_per_session = 10;
        options.role_filter = Some(RoleFilter::User);
        let results = run_search(home, "filterable-needle", &options);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].role, "user");

        options.role_filter = Some(RoleFilter::Assistant);
        let results = run_search(home, "filterable-needle", &options);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].role, "assistant");

        options.role_filter = None;
        options.provider_filter = Some("anthropic".to_string());
        options.model_filter = Some("sonnet".to_string());
        options.saved_filter = Some(true);
        options.debug_filter = Some(true);
        options.canary_filter = Some(true);
        options.before = Some(Utc::now() + Duration::days(1));
        assert!(!run_search(home, "filterable-needle", &options).is_empty());

        options.model_filter = Some("nonexistent-model".to_string());
        assert!(run_search(home, "filterable-needle", &options).is_empty());

        options.model_filter = Some("sonnet".to_string());
        options.saved_filter = Some(false);
        assert!(run_search(home, "filterable-needle", &options).is_empty());

        options.saved_filter = Some(true);
        options.after = Some(Utc::now() + Duration::days(1));
        assert!(run_search(home, "filterable-needle", &options).is_empty());
    });
}

#[test]
fn role_all_searches_user_assistant_and_metadata() {
    with_temp_home(|home| {
        let mut session = save_test_session(
            "role-all-session",
            vec![
                (Role::User, vec![text("shared-needle from the user")]),
                (
                    Role::Assistant,
                    vec![text("shared-needle from the assistant")],
                ),
            ],
        );
        session.save_label = Some("shared-needle metadata".to_string());
        session.save().expect("save metadata update");

        let mut options = SearchOptions::for_test("current-session");
        options.limit = 10;
        options.max_per_session = 10;
        options.role_filter = parse_role_filter(Some("all")).expect("parse all role");

        let results = run_search(home, "shared-needle", &options);
        let roles = results
            .iter()
            .map(|result| result.role.as_str())
            .collect::<Vec<_>>();
        assert!(roles.contains(&"user"), "all should include user messages");
        assert!(
            roles.contains(&"assistant"),
            "all should include assistant messages"
        );
        assert!(roles.contains(&"metadata"), "all should include metadata");

        options.role_filter = Some(RoleFilter::User);
        let user_results = run_search(home, "shared-needle", &options);
        assert_eq!(user_results.len(), 1);
        assert_eq!(user_results[0].role, "user");
    });
}

#[test]
fn role_parser_accepts_all_as_default_all_roles_filter() {
    assert_eq!(parse_role_filter(None).unwrap(), None);
    assert_eq!(parse_role_filter(Some("all")).unwrap(), None);
    assert_eq!(parse_role_filter(Some(" ALL ")).unwrap(), None);
    assert_eq!(
        parse_role_filter(Some("assistant")).unwrap(),
        Some(RoleFilter::Assistant)
    );
    let err = parse_role_filter(Some("browser")).expect_err("invalid role should fail");
    assert!(err.contains("all, user, assistant, or metadata"));
}

#[test]
fn context_expansion_returns_neighboring_messages_without_matching_hit() {
    with_temp_home(|home| {
        save_test_session(
            "context-session",
            vec![
                (Role::User, vec![text("context-before-line")]),
                (Role::Assistant, vec![text("context-hit-needle")]),
                (Role::User, vec![text("context-after-line")]),
            ],
        );

        let mut options = SearchOptions::for_test("current-session");
        options.context_before = 1;
        options.context_after = 1;
        let results = run_search(home, "context-hit-needle", &options);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].message_index, Some(1));
        assert_eq!(results[0].context.len(), 2);
        assert!(results[0].context[0].text.contains("context-before-line"));
        assert!(results[0].context[1].text.contains("context-after-line"));
    });
}

#[test]
fn external_codex_sessions_are_searchable_without_jcode_session_dir() {
    with_temp_home(|home| {
        let codex_dir = home.join("external/.codex/sessions/2026/05/01");
        std::fs::create_dir_all(&codex_dir).expect("create codex dir");
        let lines = [
            json!({
                "type": "session_meta",
                "payload": {
                    "id": "codex-test",
                    "timestamp": "2026-05-01T00:00:00Z",
                    "cwd": "/tmp/external-project"
                }
            }),
            json!({
                "type": "message",
                "id": "m1",
                "role": "user",
                "timestamp": "2026-05-01T00:01:00Z",
                "content": [{"type": "input_text", "text": "external before context"}]
            }),
            json!({
                "type": "message",
                "id": "m2",
                "role": "assistant",
                "timestamp": "2026-05-01T00:02:00Z",
                "content": [{"type": "output_text", "text": "external-codex-needle answer"}]
            }),
            json!({
                "type": "message",
                "id": "m3",
                "role": "user",
                "timestamp": "2026-05-01T00:03:00Z",
                "content": [{"type": "input_text", "text": "external after context"}]
            }),
        ];
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).expect("serialize codex line"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(codex_dir.join("codex-test.jsonl"), body).expect("write codex jsonl");
        std::fs::remove_dir_all(home.join("sessions")).expect("remove jcode sessions dir");

        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("codex".to_string());
        options.context_before = 1;
        options.context_after = 1;
        let report = run_report(home, "external-codex-needle", &options);

        assert_eq!(report.scanned_jcode_sessions, 0);
        assert!(report.scanned_external_sessions >= 1);
        assert_eq!(report.external_sources, vec!["codex"]);
        assert_eq!(report.results.len(), 1);
        let result = &report.results[0];
        assert_eq!(result.source, "codex");
        assert_eq!(result.session_id, "codex:codex-test");
        assert_eq!(result.working_dir.as_deref(), Some("/tmp/external-project"));
        assert_eq!(result.message_id.as_deref(), Some("m2"));
        assert!(
            result
                .context
                .iter()
                .any(|line| line.text.contains("external before context"))
        );
        assert!(
            result
                .context
                .iter()
                .any(|line| line.text.contains("external after context"))
        );
    });
}

#[test]
fn external_cursor_sessions_are_searchable_without_jcode_session_dir() {
    with_temp_home(|home| {
        let session_id = "11111111-2222-3333-4444-555555555555";
        let cursor_dir = home.join(format!(
            "external/.cursor/projects/tmp-proj/agent-transcripts/{session_id}"
        ));
        std::fs::create_dir_all(&cursor_dir).expect("create cursor dir");
        let lines = [
            json!({
                "role": "user",
                "message": {"content": [{"type": "text", "text": "cursor before context"}]}
            }),
            json!({
                "role": "assistant",
                "message": {"content": [{"type": "text", "text": "external-cursor-needle answer"}]}
            }),
            json!({
                "role": "user",
                "message": {"content": [{"type": "text", "text": "cursor after context"}]}
            }),
        ];
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).expect("serialize cursor line"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(cursor_dir.join(format!("{session_id}.jsonl")), body)
            .expect("write cursor jsonl");
        std::fs::remove_dir_all(home.join("sessions")).expect("remove jcode sessions dir");

        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("cursor".to_string());
        let report = run_report(home, "external-cursor-needle", &options);

        assert_eq!(report.scanned_jcode_sessions, 0);
        assert!(report.scanned_external_sessions >= 1);
        assert_eq!(report.external_sources, vec!["cursor"]);
        assert_eq!(report.results.len(), 1);
        let result = &report.results[0];
        assert_eq!(result.source, "cursor");
        assert_eq!(result.session_id, format!("cursor:{session_id}"));
    });
}

#[test]
fn limit_validation_reports_friendly_errors() {
    assert_eq!(
        validate_bounded_usize(Some(3), DEFAULT_LIMIT, 1, MAX_LIMIT, "limit").unwrap(),
        3
    );
    let err = validate_bounded_usize(Some(0), DEFAULT_LIMIT, 1, MAX_LIMIT, "limit")
        .expect_err("zero limit should be rejected");
    assert!(err.contains("limit must be between 1"));
    let err = validate_bounded_usize(Some(-1), DEFAULT_LIMIT, 1, MAX_LIMIT, "limit")
        .expect_err("negative limit should be rejected");
    assert!(err.contains("received -1"));
}

#[test]
fn external_opencode_sqlite_sessions_are_searchable() {
    with_temp_home(|home| {
        let db = home.join("external/.local/share/opencode/opencode.db");
        drop(crate::opencode_db::fixture::standard(&db));

        let mut options = SearchOptions::for_test("current-session");
        options.source_filter = Some("opencode".to_string());
        let report = run_report(home, "hi from assistant", &options);
        assert_eq!(report.external_sources, vec!["opencode"]);
        let result = report
            .results
            .iter()
            .find(|r| r.message_id.as_deref() == Some("msg_b"))
            .expect("assistant text hit");
        assert_eq!(result.session_id, "opencode:ses_main");
        assert_eq!(result.working_dir.as_deref(), Some("/tmp/oc-main"));
        assert_eq!(result.provider_key.as_deref(), Some("anthropic"));

        // Subagent children, archived sessions and non-text parts stay out.
        let report = run_report(home, "THINKING", &options);
        assert!(report.results.is_empty(), "reasoning parts must not match");
        let report = run_report(home, "Subagent", &options);
        assert!(report.results.is_empty(), "child sessions must be excluded");
    });
}

fn opencode_db_fixture(home: &Path) -> crate::opencode_db::fixture::Fixture {
    crate::opencode_db::fixture::Fixture::create(
        &home.join("external/.local/share/opencode/opencode.db"),
    )
}

// These fixtures go through the public Tool::execute boundary, including input
// parsing, blocking dispatch, source discovery, loading, grouping and rendering.
// JCODE_HOME redirects both Jcode and external stores into disposable files.
#[derive(Clone, Copy)]
enum OpenCodePublicFixture {
    Restored,
    Duplicates,
    EqualTimeCopies,
    DatabasePrecedence,
}

fn write_opencode_public_metadata(home: &Path, file: &str, id: &str, title: &str, updated: i64) {
    let path = home
        .join("external/.local/share/opencode/storage/session/proj")
        .join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        json!({"id": id, "title": title, "time": {"created": 1, "updated": updated}}).to_string(),
    )
    .unwrap();
    // All copied old records appear newer on disk than the restored newest one.
    let modified = if id == "ses_restored" { 1 } else { 100 };
    std::fs::File::open(path)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(modified)),
        )
        .unwrap();
}
