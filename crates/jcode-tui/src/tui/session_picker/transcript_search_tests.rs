// Purpose: Compare warm and streaming scores across edits, backspaces, replacements and reopened sessions.
// Invariants: Check cancelled work and changed files independently and keep timing benchmarks opt-in.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// └── external: tempfile [test]
use super::super::{SessionPicker, SessionSource, SessionStatus};
use super::*;
use crossterm::event::{KeyCode, KeyModifiers};

#[test]
fn warm_queries_complete_immediately_across_edits_and_backspace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("warm.jsonl");
    std::fs::write(&path, "{\"text\":\"deploy configuration cloud\"}\n").unwrap();
    let cancel = AtomicBool::new(false);
    text_cache::segments(&path, &cancel).unwrap();
    let session = external_session("warm", &path);
    let mut search = TranscriptSearch::default();
    for query in [
        "dep",
        "deploy",
        "deploy conf",
        "deploy configuration",
        "deploy",
        "clodu",
    ] {
        search.reset(query, std::iter::once(&session));
        // A future timestamp verifies scheduling does not consult a timer.
        search.started_at = Some(Instant::now() + Duration::from_secs(60));
        let deadline = Instant::now() + Duration::from_secs(5);
        while search.pending() {
            assert!(
                Instant::now() < deadline,
                "warm query {query} waited for cold work"
            );
            search.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(search.contains("warm"), "query {query} lost its match");
        if query == "clodu" {
            assert!(!search.contains_literal("warm"));
        }
    }
}

#[test]
fn typing_prepares_cold_text_for_the_latest_query_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("during-typing.jsonl");
    std::fs::write(&path, "{\"text\":\"deploy configuration\"}\n".repeat(200)).unwrap();
    let session = external_session("typing", &path);
    assert!(!text_cache::is_cached_hint(&path));
    let mut search = TranscriptSearch::default();
    search.reset("dep", std::iter::once(&session));
    let old_cancel = search.cancel.clone();
    search.reset("deploy conf", std::iter::once(&session));
    assert!(old_cancel.load(Ordering::Relaxed));
    search.started_at = Some(Instant::now() + Duration::from_secs(60));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !search.contains("typing") {
        assert!(
            Instant::now() < deadline,
            "preparation failed to serve latest query"
        );
        search.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(search.contains_literal("typing"));
}

#[test]
fn uncached_streaming_search_does_not_wait_for_a_typing_timer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oversized.jsonl");
    // Too large for warmup or decoded-text caching, so this must use cold IO.
    let mut text = format!("{}\n", r#"{"text":"needle"}"#);
    text.push_str(&" ".repeat(17 * 1024 * 1024));
    std::fs::write(&path, text).unwrap();
    let session = external_session("cold", &path);
    let mut search = TranscriptSearch::default();
    search.reset("needle", std::iter::once(&session));
    search.started_at = Some(Instant::now() + Duration::from_secs(60));
    search.poll();
    assert!(search.started_at.is_none());
    assert!(search.candidates.is_empty());
    let deadline = Instant::now() + Duration::from_secs(5);
    while search.pending() {
        assert!(
            Instant::now() < deadline,
            "cold search waited for typing timer"
        );
        search.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(search.contains_literal("cold"));
    assert!(!text_cache::is_cached_hint(&path));
}

#[test]
fn cached_literal_exclusions_do_not_hide_future_fuzzy_matches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fuzzy.json");
    std::fs::write(&path, r#"{"text":"cloud"}"#).unwrap();
    let cancel = AtomicBool::new(false);
    assert!(!paths_match_mode(
        std::slice::from_ref(&path),
        &["clod".into()],
        &cancel,
        false
    ));
    assert!(!paths_match_mode(
        std::slice::from_ref(&path),
        &["clodu".into()],
        &cancel,
        false
    ));
    assert!(paths_match_scored(&[path], &["clodu".into()], &cancel).is_some());
}

#[test]
fn cached_path_scores_preserve_first_path_and_cross_file_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.json");
    let second = dir.path().join("second.json");
    std::fs::write(&first, r#"{"text":"configuration deploy"}"#).unwrap();
    std::fs::write(&second, r#"{"text":"config cloud"}"#).unwrap();
    let paths = vec![first, second];
    let cancel = AtomicBool::new(false);
    for path in &paths {
        text_cache::segments(path, &cancel).unwrap();
    }
    for (query, fuzzy) in [
        ("deploy cloud", false),
        ("conifg clodu", true),
        ("absent", false),
    ] {
        let tokens = search_query_tokens(query);
        let mut scores = WordScores::default();
        let mut reference = Scan::new(&tokens, &[], &cancel, mode(fuzzy), &mut scores);
        for path in &paths {
            scan_file_streaming(path, &mut reference);
            if reference.complete() {
                break;
            }
        }
        assert_eq!(
            cached_paths_scan(&paths, &tokens, &cancel, fuzzy),
            Some(reference.all_found().then_some(reference.score))
        );
    }
}

#[test]
fn missing_native_alternative_does_not_delay_resident_fuzzy_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("session.json");
    let missing_journal = dir.path().join("session.journal.jsonl");
    std::fs::write(&snapshot, r#"{"text":"cloud deployment"}"#).unwrap();
    let cancel = AtomicBool::new(false);
    text_cache::segments(&snapshot, &cancel).unwrap();
    let tokens = search_query_tokens("clodu");
    let paths = vec![missing_journal, snapshot];
    let expected = scan_paths(&paths, &tokens, &cancel, true);
    assert!(expected.is_some());
    assert_eq!(
        cached_paths_scan(&paths, &tokens, &cancel, true),
        Some(expected)
    );
}

#[test]
fn incremental_token_sequences_match_fresh_streaming_results_and_scores() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("equivalence.jsonl");
    std::fs::write(&path, "{\"text\":\"deployment café clod configuration\"}\n{broken\n{\"text\":\"deploy cloud config βeta\"}\n").unwrap();
    let cancel = AtomicBool::new(false);
    text_cache::segments(&path, &cancel).unwrap();
    let words = [
        "dep", "deploy", "deply", "cloud", "clodu", "café", "cafe", "βeta", "absent",
    ];
    for fuzzy in [false, true] {
        for first in words {
            for second in words {
                let tokens = vec![first.to_string(), second.to_string()];
                let mut scores = WordScores::default();
                let mut reference = Scan::new(&tokens, &[], &cancel, mode(fuzzy), &mut scores);
                scan_file_streaming(&path, &mut reference);
                let expected = reference.all_found().then_some(reference.score);
                assert_eq!(
                    cached_paths_scan(std::slice::from_ref(&path), &tokens, &cancel, fuzzy),
                    Some(expected),
                    "tokens={tokens:?} fuzzy={fuzzy}"
                );
                assert_eq!(
                    scan_paths(std::slice::from_ref(&path), &tokens, &cancel, fuzzy),
                    expected
                );
            }
        }
    }
}

#[test]
fn warm_hint_cannot_publish_stale_content_after_file_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("changed.json");
    let cancel = AtomicBool::new(false);
    std::fs::write(&path, r#"{"text":"oldneedle"}"#).unwrap();
    text_cache::segments(&path, &cancel).unwrap();
    std::fs::write(&path, r#"{"text":"replacement words"}"#).unwrap();
    // The hint only try-locks the cache, so a concurrent test's cache access
    // reads as "not cached"; only the resident entry can make it true.
    assert!((0..1000).any(|_| text_cache::is_cached_hint(&path) || {
        std::thread::yield_now();
        false
    }));
    assert_eq!(
        cached_paths_scan(
            std::slice::from_ref(&path),
            &["oldneedle".into()],
            &cancel,
            false
        ),
        None
    );
    assert!(!paths_match_mode(
        &[path],
        &["oldneedle".into()],
        &cancel,
        false
    ));
}

#[test]
#[ignore = "manual incremental typing readiness measurement"]
fn benchmark_incremental_query_readiness() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("incremental.jsonl");
    let record = format!(
        "{{\"text\":\"{} searchalpha betabravo\"}}\n",
        "ordinary text ".repeat(40)
    );
    std::fs::write(&path, record.repeat(300)).unwrap();
    let session = external_session("incremental", &path);
    // Prepare the query-independent text exactly as a preceding search would.
    assert!(paths_match_mode(
        &[path],
        &["searchalpha".into()],
        &AtomicBool::new(false),
        false
    ));
    let mut search = TranscriptSearch::default();
    let mut samples = Vec::new();
    for query in [
        "searchal",
        "searchalpha",
        "searchalpha bet",
        "searchalpha beta",
        "searchalpha",
    ] {
        let start = Instant::now();
        search.reset(query, std::iter::once(&session));
        let deadline = start + Duration::from_secs(5);
        while !search.contains("incremental") {
            assert!(Instant::now() < deadline, "query {query} timed out");
            search.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!(
        "incremental query first-result readiness_ms={samples:?} (warm transcript, immediate scheduling, modeled 1ms polling, includes query edits and backspace)"
    );
}

#[test]
fn repeated_search_and_reopened_picker_observe_transcript_changes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("session.jsonl");
    std::fs::write(&path, "{\"text\":\"cachealpha cachebeta\"}\n").unwrap();
    let session = external_session("cache-flow", &path);
    let run = |query: &str| {
        let mut search = TranscriptSearch::default();
        search.reset(query, std::iter::once(&session));
        search.started_at = Some(Instant::now());
        let deadline = Instant::now() + Duration::from_secs(5);
        while search.pending() {
            assert!(Instant::now() < deadline);
            search.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        search.contains("cache-flow")
    };
    assert!(run("cachealpha"));
    assert!(run("cachebeta"));
    assert!(run("cachealpha"));
    std::fs::write(
        &path,
        "{\"text\":\"replacement content with a different length\"}\n",
    )
    .unwrap();
    assert!(!run("cachealpha"));
    assert!(run("replacement"));
    std::fs::remove_file(&path).unwrap();
    assert!(!run("replacement"));
}

#[test]
#[ignore = "manual cold versus warm transcript search measurement"]
fn benchmark_reusable_transcript_search() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("search.jsonl");
    let record = format!(
        "{{\"text\":\"{}\"}}\n",
        "ordinary transcript words ".repeat(30)
    );
    std::fs::write(&path, record.repeat(1000)).unwrap();
    let cancel = AtomicBool::new(false);
    let paths = vec![path];
    // Absent terms force a complete scan rather than a lucky early match.
    let cold = Instant::now();
    assert!(!paths_match_mode(
        &paths,
        &["missingcoldneedle".into()],
        &cancel,
        false
    ));
    let cold = cold.elapsed();
    let mut samples = Vec::new();
    for index in 0..30 {
        let start = Instant::now();
        assert!(!paths_match_mode(
            &paths,
            &[format!("missingwarmneedle{index}")],
            &cancel,
            false
        ));
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "reusable transcript search: cold_ms={:.3} warm_p50_ms={:.3} warm_p95_ms={:.3} samples=30 (scan only, debounce excluded)",
        cold.as_secs_f64() * 1000.0,
        samples[15],
        samples[28]
    );
}

fn external_session(id: &str, path: &Path) -> SessionInfo {
    let now = chrono::Utc::now();
    SessionInfo {
        id: id.into(),
        parent_id: None,
        short_name: id.into(),
        icon: "x".into(),
        title: "Metadata title".into(),
        message_count: 1,
        user_message_count: 1,
        assistant_message_count: 0,
        created_at: now,
        last_message_time: now,
        last_active_at: None,
        working_dir: None,
        model: None,
        provider_key: None,
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 1,
        first_user_prompt: None,
        messages_preview: Vec::new(),
        search_index: "metadata title".into(),
        server_name: None,
        server_icon: None,
        source: SessionSource::Codex,
        resume_target: ResumeTarget::CodexSession {
            session_id: id.into(),
            session_path: path.to_string_lossy().into_owned(),
        },
        external_path: Some(path.to_string_lossy().into_owned()),
        user_intention: None,
        todo_statuses: Vec::new(),
    }
}

fn wait_for_search(picker: &mut SessionPicker) {
    if picker.transcript_search.started_at.is_some() {
        picker.transcript_search.started_at = Some(Instant::now());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while picker.transcript_search.pending() {
        assert!(Instant::now() < deadline, "transcript search timed out");
        picker.poll_transcript_search();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[path = "transcript_search/tests/matching.rs"]
mod matching;
#[path = "transcript_search/tests/selection.rs"]
mod selection;
