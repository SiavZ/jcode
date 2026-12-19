// Purpose: Compare narrowed prefix searches, generation isolation and fuzzy scores against fresh scans.
// Invariants: Keep misses scoped to validated text and mode, avoid cold hydration and bound byte and entry growth.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

fn tokens(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn long_queries_bound_prefix_probes_and_fall_back_safely() {
    let mut cache = Cache::default();
    let text = Arc::new(Segments::default());
    cache.insert(&text, "x", false, None);
    assert_eq!(
        cache.get(&text, &"x".repeat(MAX_TOKEN_BYTES + 1), false),
        None
    );
    let prefix = "界".repeat(MAX_PREFIX_PROBES + 1);
    cache.insert(&text, &prefix, false, None);
    assert_eq!(cache.get(&text, &format!("{prefix}面"), false), None);
    assert_eq!(cache.get(&text, &prefix, false), Some(None));
}

#[test]
fn completed_tokens_and_backspacing_reuse_positive_and_negative_evidence() {
    let cache = Mutex::new(Cache::default());
    let text = Arc::new(Segments::from(tokens(&["alpha beta"])));
    let cancel = AtomicBool::new(false);
    let mut calls = 0;
    for query in [
        tokens(&["alpha", "absent"]),
        tokens(&["alpha", "absent", "beta"]),
        tokens(&["alpha", "absent"]),
    ] {
        let result = resolve(
            &cache,
            &text,
            &query,
            &cancel,
            false,
            |text, token, cancel, fuzzy| {
                calls += 1;
                scan_token(text, token, cancel, fuzzy)
            },
        )
        .unwrap();
        assert_eq!(result[0], Some(hit(0)));
        assert_eq!(result[1], None);
    }
    assert_eq!(calls, 3);
}

#[test]
fn validated_generation_changes_invalidate_results() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcript.json");
    let cancel = AtomicBool::new(false);
    let query = tokens(&["alpha"]);
    std::fs::write(&path, "\"alpha\"").unwrap();
    assert_eq!(
        matches(&path, &query, &cancel, false),
        Some(vec![Some(hit(0))])
    );
    std::fs::write(&path, "\"replacement\"").unwrap();
    assert_eq!(matches(&path, &query, &cancel, false), Some(vec![None]));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(matches(&path, &query, &cancel, false), None);
}

#[test]
fn fuzzy_matches_single_scan_first_segment_scores_and_separate_mode() {
    let text = Arc::new(Segments::from(tokens(&["alphabet betta", "alpha beta"])));
    let query = tokens(&["alpha", "beta", "unmatched", "alp"]);
    let cancel = AtomicBool::new(false);
    let mut scores = super::super::WordScores::default();
    let mut scan = super::super::Scan::new(
        &query,
        &[],
        &cancel,
        super::super::ScanMode::Fuzzy,
        &mut scores,
    );
    for (segment, source) in text.iter() {
        let _ = scan.normalized_text::<serde_json::Error>(segment, source);
    }
    let cache = Mutex::new(Cache::default());
    let result = resolve(&cache, &text, &query, &cancel, true, scan_token).unwrap();
    assert_eq!(
        resolve(&cache, &text, &query, &cancel, true, |_, _, _, _| {
            panic!("completed fuzzy tokens must be reused")
        }),
        Some(result.clone())
    );
    assert_eq!(
        result.iter().flatten().map(|hit| hit.score).sum::<i64>(),
        scan.score
    );
    assert_eq!(
        result.iter().map(Option::is_some).collect::<Vec<_>>(),
        scan.found
    );
    let literal = resolve(&cache, &text, &query, &cancel, false, scan_token).unwrap();
    assert!(literal.iter().flatten().all(|hit| hit.score == 0));
    assert!(result[0].unwrap().score > 0);
}

#[test]
fn literal_extensions_scan_only_segments_matching_their_prefix() {
    let cache = Mutex::new(Cache::default());
    let text = Arc::new(Segments {
        text: tokens(&["alpine", "nothing", "alpha tool", "beta", "alpha prompt"]),
        sources: vec![
            Source::Other,
            Source::User,
            Source::ToolOutput,
            Source::User,
            Source::User,
        ],
    });
    let cancel = AtomicBool::new(false);
    let never = |_: &Segments, _: &str, _: &AtomicBool, _: bool| -> Option<Option<Hit>> {
        panic!("extension must reuse its prefix's segments")
    };
    let resolve_one =
        |token: &str| resolve(&cache, &text, &tokens(&[token]), &cancel, false, &never).unwrap()[0];
    let user = Some(Hit {
        score: 0,
        source: Source::User,
    });
    assert_eq!(resolve_one("al"), user);
    assert_eq!(resolve_one("alp"), user);
    assert_eq!(resolve_one("alpha"), user);
    assert_eq!(
        resolve_one("alpine"),
        Some(Hit {
            score: 0,
            source: Source::Other
        })
    );
    assert_eq!(resolve_one("alphax"), None);
    // Narrowed evidence agrees with a full scan.
    for token in ["alp", "alpha", "alpine", "alphax", "alpha tool"] {
        assert_eq!(
            scan_token(&text, token, &cancel, false).unwrap(),
            resolve_one(token),
            "{token}"
        );
    }
    let narrowed = cache.lock().unwrap().narrowing(&text, "alphaz").unwrap();
    assert_eq!(&*narrowed, &[2, 4]);
}

#[test]
fn cancellation_keeps_completed_work_not_incomplete_negatives() {
    let cache = Mutex::new(Cache::default());
    let text = Arc::new(Segments::from(tokens(&["alpha"])));
    let cancel = AtomicBool::new(false);
    let query = tokens(&["alpha", "absent", "missing"]);
    assert!(
        resolve(
            &cache,
            &text,
            &query,
            &cancel,
            false,
            |text, token, cancel, fuzzy| {
                if token == "missing" {
                    cancel.store(true, Ordering::Relaxed);
                    return None;
                }
                scan_token(text, token, cancel, fuzzy)
            }
        )
        .is_none()
    );
    let mut guard = cache.lock().unwrap();
    assert_eq!(guard.get(&text, "alpha", false), Some(Some(hit(0))));
    assert_eq!(guard.get(&text, "absent", false), Some(None));
    assert_eq!(guard.get(&text, "missing", false), None);
    drop(guard);
    assert!(scan_token(&text, "missing", &cancel, false).is_none());
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(
        resolve(&cache, &text, &query, &cancel, false, scan_token),
        Some(vec![Some(hit(0)), None, None])
    );
}

#[test]
fn cache_only_lookup_never_hydrates_missing_or_invalidated_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("warm.json");
    let query = tokens(&["alpha", "missing"]);
    let cancel = AtomicBool::new(false);
    let mut scores = super::super::WordScores::default();
    std::fs::write(&path, "\"alpha\"").unwrap();
    assert_eq!(
        matches_cached_with_scores(&path, &query, &cancel, false, &mut scores),
        None
    );
    assert!(super::super::text_cache::cached_segments(&path, &cancel).is_none());
    let expected = Some(vec![Some(hit(0)), None]);
    assert_eq!(
        matches_with_scores(&path, &query, &cancel, false, &mut scores),
        expected
    );
    assert_eq!(matches_cached(&path, &query, &cancel, false), expected);
    std::fs::write(&path, "\"replacement\"").unwrap();
    assert_eq!(
        matches_cached_with_scores(&path, &query, &cancel, false, &mut scores),
        None
    );
    assert!(super::super::text_cache::cached_segments(&path, &cancel).is_none());
    assert_eq!(
        matches_with_scores(&path, &query, &cancel, false, &mut scores),
        Some(vec![None, None])
    );
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(
        matches_cached_with_scores(&path, &query, &cancel, false, &mut scores),
        None
    );
}

#[test]
fn shared_word_scores_preserve_results_across_transcript_generations() {
    let dir = tempfile::tempdir().unwrap();
    let query = tokens(&["conifg", "alpha", "missing", "café"]);
    let cancel = AtomicBool::new(false);
    let mut scores = super::super::WordScores::default();
    for (index, text) in [
        tokens(&["config café alphabet", "alpha config"]),
        tokens(&["config alphabet café", "alpha"]),
    ]
    .into_iter()
    .enumerate()
    {
        let segments = Segments::from(text.clone());
        let expected = query
            .iter()
            .map(|token| scan_token(&segments, token, &cancel, true).unwrap())
            .collect::<Vec<_>>();
        let path = dir.path().join(format!("{index}.json"));
        std::fs::write(&path, serde_json::to_vec(&text).unwrap()).unwrap();
        assert_eq!(
            matches_with_scores(&path, &query, &cancel, true, &mut scores),
            Some(expected.clone())
        );
        assert_eq!(
            matches_cached_with_scores(&path, &query, &cancel, true, &mut scores),
            Some(expected)
        );
    }
}

#[test]
fn literal_negative_extensions_skip_scans_but_not_backspacing_or_fuzzy() {
    let cache = Mutex::new(Cache::default());
    let text = Arc::new(Segments::from(tokens(&["alphabet"])));
    let cancel = AtomicBool::new(false);
    assert_eq!(
        resolve(&cache, &text, &tokens(&["zz"]), &cancel, false, scan_token),
        Some(vec![None])
    );
    assert_eq!(
        resolve(
            &cache,
            &text,
            &tokens(&["zzmore"]),
            &cancel,
            false,
            |_, _, _, _| panic!("absent literal prefix proves extension absent")
        ),
        Some(vec![None])
    );
    let mut calls = 0;
    for (token, fuzzy) in [("z", false), ("zzmore", true)] {
        assert_eq!(
            resolve(
                &cache,
                &text,
                &tokens(&[token]),
                &cancel,
                fuzzy,
                |text, token, cancel, fuzzy| {
                    calls += 1;
                    scan_token(text, token, cancel, fuzzy)
                }
            ),
            Some(vec![None])
        );
    }
    // Short literal tokens resolve through the segment-recording scan, so
    // only the fuzzy lookup reaches the injected scanner.
    assert_eq!(calls, 1);
    let mut guard = cache.lock().unwrap();
    guard.insert(&text, "alpha", false, Some(hit(0)));
    assert_eq!(guard.get(&text, "alphabeta", false), None);
    guard.insert(&text, "missing", true, None);
    assert_eq!(guard.get(&text, "missinglonger", true), None);
    assert_eq!(guard.get(&text, "missinglonger", false), None);
    let other = Arc::new(Segments::from(tokens(&["zzmore"])));
    assert_eq!(guard.get(&other, "zzmore", false), None);
    guard.insert(&text, "界", false, None);
    assert_eq!(guard.get(&text, "界面", false), Some(None));
    assert_eq!(guard.get(&text, "", false), None);
}

#[test]
fn warm_lookups_do_not_prune_unrelated_generations() {
    let mut cache = Cache::default();
    let stale = Arc::new(Segments::from(tokens(&["stale"])));
    let stale_key = Arc::as_ptr(&stale) as usize;
    cache.insert(&stale, "old", false, Some(hit(0)));
    drop(stale);
    let live = Arc::new(Segments::from(tokens(&["live"])));
    cache.insert(&live, "hit", false, Some(hit(0)));
    let insertions = cache.insertions;
    for _ in 0..PRUNE_EVERY * 2 {
        assert_eq!(cache.get(&live, "hit", false), Some(Some(hit(0))));
        assert_eq!(cache.get(&live, "unknown", true), None);
    }
    assert_eq!(cache.insertions, insertions);
    assert!(cache.generations.contains_key(&stale_key));
    for i in 0..PRUNE_EVERY {
        cache.insert(&live, &format!("new-{i}"), false, Some(hit(0)));
    }
    assert!(!cache.generations.contains_key(&stale_key));
    assert_eq!(cache.entries, PRUNE_EVERY + 1);
}

#[test]
fn generation_maps_and_batch_lru_keep_recent_hits_at_full_capacity() {
    let mut cache = Cache::default();
    let texts: Vec<_> = (0..256).map(|_| Arc::new(Segments::default())).collect();
    for text in &texts {
        for token in 0..16 {
            cache.insert(text, &format!("token-{token}!"), false, Some(hit(0)));
        }
    }
    assert_eq!(cache.entries, MAX_ENTRIES);
    assert_eq!(cache.generations.len(), 256);
    assert_eq!(cache.get(&texts[0], "token-0!", false), Some(Some(hit(0))));
    assert_eq!(cache.get(&texts[0], "token-0!", true), None);
    cache.insert(&texts[255], "new", false, Some(hit(0)));
    assert!(cache.entries <= MAX_ENTRIES * 7 / 8);
    assert_eq!(cache.get(&texts[0], "token-0!", false), Some(Some(hit(0))));
    assert_eq!(cache.get(&texts[0], "token-1!", false), None);
    assert_eq!(cache.get(&texts[255], "new", false), Some(Some(hit(0))));
    assert!(cache.bytes <= MAX_BYTES);
}

#[test]
fn weak_generations_lru_entry_and_key_byte_limits() {
    let mut cache = Cache::default();
    let text = Arc::new(Segments::default());
    cache.insert(&text, "old", false, None);
    let distinct_generation = Arc::new(Segments::default());
    assert_eq!(cache.get(&distinct_generation, "old", false), None);
    let weak = Arc::downgrade(&text);
    drop(text);
    assert!(weak.upgrade().is_none());
    cache.prune();
    assert_eq!(cache.entries, 0);
    assert!(cache.generations.is_empty());
    let text = Arc::new(Segments::default());
    for i in 0..MAX_ENTRIES {
        cache.insert(&text, &format!("{i}!"), false, None);
    }
    assert_eq!(cache.get(&text, "0!", false), Some(None));
    cache.insert(&text, "new", false, Some(hit(0)));
    assert_eq!(cache.get(&text, "1!", false), None);
    assert_eq!(cache.get(&text, "0!", false), Some(None));
    for i in 0..MAX_ENTRIES {
        cache.insert(&text, &format!("{i}{}", "x".repeat(1000)), false, None);
    }
    assert!(cache.bytes <= MAX_BYTES);
    assert!(cache.entries <= MAX_ENTRIES);
    let oversized = "x".repeat(MAX_TOKEN_BYTES + 1);
    cache.insert(&text, &oversized, false, None);
    assert_eq!(cache.get(&text, &oversized, false), None);
    assert_eq!(
        cache.bytes,
        cache.generations.len() * GENERATION_BYTES
            + cache
                .generations
                .values()
                .flat_map(|generation| generation.modes.iter())
                .flat_map(|mode| mode.values())
                .map(|entry| entry.bytes)
                .sum::<usize>()
    );
}
