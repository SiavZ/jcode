// Purpose: Compare candidate order and early publication with full-text matching across missing, malformed and changing files.
// Invariants: Keep metadata scoring off the keystroke path and prevent cancelled workers from replacing newer matches.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn candidate_priority_prefers_opening_then_intent_and_preserves_ties() {
    let query = "repair the broken search";
    let candidate = |id: &str, intent: &str, opening: &str| Candidate {
        entry: Arc::new(Entry {
            id: id.into(),
            paths: Vec::new(),
            search_index: query.into(),
            title: String::new(),
            short_name: String::new(),
            save_label: None,
            has_prompt: !opening.is_empty(),
            opening_prompt: opening.into(),
            user_intention: String::new(),
            intent_text: intent.into(),
            working_dir: None,
            server_name: None,
            cloud: false,
            opencode_db: None,
            recency: 0,
        }),
        missing_tokens: Vec::new(),
        exact_field: false,
        prior: Vec::new(),
    };
    let candidates = vec![
        candidate("weak-first", "unrelated", ""),
        candidate("weak-second", "unrelated", ""),
        candidate("intent", "Repair Search", ""),
        candidate("opening", query, query),
    ];
    let ranked = prioritize_candidates(
        candidates,
        &PhraseQuery::new(query),
        &search_query_tokens(query),
        &[],
        &AtomicBool::new(false),
    );
    assert_eq!(
        ranked
            .iter()
            .map(|(candidate, _)| candidate.id.as_str())
            .collect::<Vec<_>>(),
        ["opening", "intent", "weak-first", "weak-second"]
    );
}

#[test]
fn progressive_search_publishes_best_opening_in_first_batch_and_keeps_weak_matches() {
    let query = "repair the broken search";
    let mut sessions: Vec<_> = (0..130)
        .map(|index| {
            let mut session = external_session(&format!("weak-{index}"), Path::new("unused"));
            session.search_index = query.into();
            session.first_user_prompt = Some("unrelated opening request".into());
            session
        })
        .collect();
    let mut best = external_session("best", Path::new("unused"));
    best.search_index = query.into();
    best.first_user_prompt = Some(query.into());
    sessions.push(best);
    let mut search = TranscriptSearch::default();
    search.reset(query, sessions.iter());
    search.started_at = Some(Instant::now());
    let deadline = Instant::now() + Duration::from_secs(5);
    while search.ranks.is_empty() {
        assert!(
            Instant::now() < deadline,
            "search did not publish a first batch"
        );
        search.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        search.contains("best"),
        "strongest opening must arrive in the first batch"
    );
    while search.pending() {
        assert!(Instant::now() < deadline, "search did not finish");
        search.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(search.ranks.len(), sessions.len());
}

#[test]
fn transcript_search_tolerates_transposed_query_words() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("session.json");
    std::fs::write(
        &path,
        r#"{"messages":[{"text":"cloud acceptance"},{"text":"todo list"}]}"#,
    )
    .unwrap();
    assert!(paths_match(
        std::slice::from_ref(&path),
        &search_query_tokens("clodu tood"),
        &AtomicBool::new(false),
    ));
    assert!(!paths_match(
        &[path],
        &search_query_tokens("clodu absent"),
        &AtomicBool::new(false),
    ));
}

#[test]
fn full_text_matches_tokens_in_any_order_across_snapshot_and_journal() {
    let temp = tempfile::tempdir().unwrap();
    let snapshot = temp.path().join("snapshot.json");
    let journal = temp.path().join("journal.jsonl");
    std::fs::write(&snapshot, r#"{"messages":[{"text":"DEPLOY the API"}]}"#).unwrap();
    std::fs::write(
        &journal,
        "{\"text\":\"other turn\"}\n{\"text\":\"caf\\u00e9\\nworks\"}\n",
    )
    .unwrap();
    let tokens = search_query_tokens("café api deploy");
    assert!(paths_match(
        &[snapshot.clone(), journal.clone()],
        &tokens,
        &AtomicBool::new(false)
    ));
    assert!(!paths_match(
        &[snapshot, journal],
        &search_query_tokens("missing api"),
        &AtomicBool::new(false)
    ));
}

#[test]
fn full_text_ignores_json_keys_and_cancellation_stops_scan() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("snapshot.json");
    std::fs::write(
        &path,
        r#"{"notprose":"real content","nested":[true,42,null,1.5]}"#,
    )
    .unwrap();
    assert!(!paths_match(
        std::slice::from_ref(&path),
        &search_query_tokens("notprose"),
        &AtomicBool::new(false)
    ));
    assert!(!paths_match(
        std::slice::from_ref(&path),
        &search_query_tokens("real"),
        &AtomicBool::new(true)
    ));
    assert!(paths_match(
        &[path],
        &search_query_tokens("real"),
        &AtomicBool::new(false)
    ));
}

#[test]
fn picker_finds_unsampled_middle_without_loading_preview() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.jsonl");
    let text = format!(
        "{} middleonlyplatypus {}",
        "x".repeat(80_000),
        "y".repeat(80_000)
    );
    std::fs::write(&path, serde_json::json!({"content":text}).to_string()).unwrap();
    let session = external_session("middle", &path);
    let mut picker = SessionPicker::new(vec![session]);
    picker.search_query = "MIDDLEONLYPLATYPUS title".into();
    picker.rebuild_items();
    assert!(
        picker.search_selection.holding() && !picker.transcript_search.has_results(),
        "sample must not already contain the needle"
    );
    assert!(picker.pending_preview_load.is_none());
    wait_for_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 1);
    assert_eq!(picker.selected_session().unwrap().id, "middle");
    assert!(picker.pending_preview_load.is_none());
}

#[test]
fn changed_query_cancels_old_worker_and_ignores_its_results() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.jsonl");
    std::fs::write(&path, r#"{"content":"oldneedle newneedle"}"#).unwrap();
    let mut picker = SessionPicker::new(vec![external_session("one", &path)]);
    picker.search_query = "oldneedle".into();
    picker.rebuild_items();
    picker.transcript_search.started_at = Some(Instant::now());
    picker.poll_transcript_search();
    let cancelled = picker.transcript_search.cancel.clone();
    picker.search_query = "absentneedle".into();
    picker.rebuild_items();
    assert!(cancelled.load(Ordering::Relaxed));
    wait_for_search(&mut picker);
    assert!(picker.visible_sessions.is_empty());
    picker.search_query.clear();
    picker.rebuild_items();
    assert!(!picker.transcript_search.pending());
    assert_eq!(picker.visible_sessions.len(), 1);
}

#[test]
fn typing_starts_cold_work_on_first_poll_and_metadata_is_async() {
    let temp = tempfile::tempdir().unwrap();
    let session = external_session("one", &temp.path().join("absent.jsonl"));
    let mut picker = SessionPicker::new(vec![session]);
    picker.search_query = "needle".into();
    picker.rebuild_items();
    picker.poll_transcript_search();
    assert!(picker.transcript_search.started_at.is_none());
    assert!(picker.transcript_search.candidates.is_empty());
    picker.search_query = "TITLE metadata".into();
    picker.rebuild_items();
    assert!(picker.transcript_search.pending());
    wait_for_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 1);
    assert!(!picker.transcript_search.pending());
}

#[test]
fn fuzzy_metadata_matching_runs_on_worker_not_on_keystroke() {
    let temp = tempfile::tempdir().unwrap();
    let mut session = external_session("one", &temp.path().join("absent.jsonl"));
    session.search_index = "config deploy".into();
    let mut picker = SessionPicker::new(vec![session]);
    picker.search_query = "conifg".into();
    picker.rebuild_items();
    // The row on screen is the held pre-query list, not a match.
    assert!(picker.search_selection.holding());
    assert!(!picker.transcript_search.has_results());
    assert!(picker.transcript_search.receiver.is_none());
    assert!(picker.transcript_search.candidates.is_empty());
    wait_for_search(&mut picker);
    assert_eq!(picker.selected_session().unwrap().id, "one");
    assert!(!picker.transcript_search.contains_literal("one"));
}

#[test]
#[ignore = "manual typing latency benchmark, prints old synchronous matching versus key handling"]
fn benchmark_resume_search_keystroke_latency() {
    let temp = tempfile::tempdir().unwrap();
    let sessions: Vec<_> = (0..100)
        .map(|i| {
            let mut session =
                external_session(&format!("bench-{i}"), &temp.path().join("absent.jsonl"));
            session.search_index =
                "deployment performance synchronization throughput ".repeat(1400);
            session
        })
        .collect();
    let baseline = Instant::now();
    let tokens = search_query_tokens("modal cli");
    let fuzzy = jcode_fuzzy::PreparedTokenQuery::new("modal cli");
    for session in &sessions {
        for token in &tokens {
            std::hint::black_box(
                jcode_fuzzy::PreparedTokenQuery::new(token)
                    .matches_search_text(&session.search_index),
            );
        }
        std::hint::black_box(fuzzy.matches_search_text(&session.search_index));
    }
    let baseline = baseline.elapsed();
    let mut picker = SessionPicker::new(sessions);
    picker.search_active = true;
    picker.search_query = "modal cl".into();
    let start = Instant::now();
    picker
        .handle_search_key(KeyCode::Char('i'), KeyModifiers::NONE)
        .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(picker.search_query, "modal cli");
    assert!(picker.transcript_search.receiver.is_none());
    eprintln!(
        "100 sessions x 64 KiB: old synchronous matching {baseline:?}, new full key handler {elapsed:?}"
    );
}

#[test]
fn large_history_defers_even_literal_metadata_matching() {
    let temp = tempfile::tempdir().unwrap();
    let mut session = external_session("large", &temp.path().join("absent.jsonl"));
    session.search_index = format!("{} modal cli", "x".repeat(IMMEDIATE_METADATA_BYTES + 1));
    let mut picker = SessionPicker::new(vec![session]);
    picker.search_query = "modal cli".into();
    picker.rebuild_items();
    assert!(picker.transcript_search.defers_metadata());
    assert!(picker.search_selection.holding());
    // Candidate selection reads every index, so it is left to the worker.
    assert!(picker.transcript_search.candidates.is_empty());
    assert!(picker.transcript_search.pending());
    wait_for_search(&mut picker);
    assert_eq!(picker.selected_session().unwrap().id, "large");
    assert!(picker.transcript_search.contains_literal("large"));
}

#[test]
fn literal_transcript_hit_outranks_newer_fuzzy_metadata_hit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.jsonl");
    std::fs::write(
        &path,
        r#"{"text":"optimizing muse kernels with modal cli"}"#,
    )
    .unwrap();
    let exact = external_session("kernels", &path);
    let mut fuzzy = external_session("unrelated", &temp.path().join("absent.jsonl"));
    fuzzy.search_index = "model cli".into();
    fuzzy.last_message_time = exact.last_message_time + chrono::Duration::seconds(10);
    let mut picker = SessionPicker::new(vec![fuzzy, exact]);
    picker.search_query = "modal cli".into();
    picker.rebuild_items();
    wait_for_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 2);
    let first = picker.session_by_ref(picker.visible_sessions[0]).unwrap();
    assert_eq!(first.id, "kernels");
    assert!(picker.transcript_search.contains_literal("kernels"));
    assert!(!picker.transcript_search.contains_literal("unrelated"));
}

#[test]
fn session_refresh_restarts_search_for_new_transcript_paths() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.jsonl");
    std::fs::write(&path, r#"{"content":"freshneedle"}"#).unwrap();
    let mut picker = SessionPicker::new(vec![]);
    picker.search_query = "freshneedle".into();
    picker.rebuild_items();
    picker.reseed_grouped(vec![], vec![external_session("fresh", &path)]);
    wait_for_search(&mut picker);
    assert_eq!(picker.selected_session().unwrap().id, "fresh");
    assert_eq!(picker.search_query, "freshneedle");
}

#[test]
fn journal_search_skips_corrupt_records_and_missing_files() {
    let temp = tempfile::tempdir().unwrap();
    let journal = temp.path().join("session.journal.jsonl");
    std::fs::write(&journal, "not JSON\n{\"text\":\"laterneedle\"}\n").unwrap();
    assert!(paths_match(
        &[temp.path().join("missing.json"), journal],
        &search_query_tokens("laterneedle"),
        &AtomicBool::new(false),
    ));
}

#[test]
fn failed_snapshot_scan_preserves_matches_and_continues_to_journal() {
    let temp = tempfile::tempdir().unwrap();
    let snapshot = temp.path().join("snapshot.json");
    let journal = temp.path().join("journal.jsonl");
    std::fs::write(&snapshot, r#"{"text":"snapshotneedle", broken}"#).unwrap();
    std::fs::write(&journal, "{\"text\":\"journalneedle\"}\n").unwrap();
    assert!(paths_match(
        &[snapshot, journal.clone()],
        &search_query_tokens("snapshotneedle journalneedle"),
        &AtomicBool::new(false),
    ));
    // Opening a directory either fails immediately or fails on read, depending on OS.
    assert!(paths_match(
        &[temp.path().to_path_buf(), journal],
        &search_query_tokens("journalneedle"),
        &AtomicBool::new(false),
    ));
}
