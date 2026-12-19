// Purpose: Check token-hash index candidates, incremental updates and persistence, unreadable files, Bloom filter accuracy and size, and resident memory accounting.
// Invariants: Unchanged files are not reread, unreadable files stay candidates, Bloom filters have no false negatives, and over-length terms match every file.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_index/tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn spec(key: &str, mtime_ms: u64, size: u64) -> IndexFileSpec {
    IndexFileSpec {
        key: key.to_string(),
        mtime_ms,
        size,
    }
}

#[test]
fn candidates_respect_min_term_matches_and_wildcards() {
    let texts = ["alpha beta gamma", "alpha delta", "unrelated words"];
    let specs: Vec<IndexFileSpec> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| spec(&format!("file-{i}"), 1, text.len() as u64))
        .collect();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let index_path = temp.path().join("index.bin");
    let index = build_or_update(&index_path, &specs, &|slot| Some(texts[slot].to_string()))
        .expect("build index");

    let terms = vec!["alpha".to_string(), "beta".to_string()];
    assert_eq!(index.candidate_slots(&terms, 2), vec![0]);
    assert_eq!(index.candidate_slots(&terms, 1), vec![0, 1]);

    // Terms longer than the index cap match everything.
    let long_term = vec!["x".repeat(MAX_INDEX_TOKEN_LEN + 1)];
    assert_eq!(index.candidate_slots(&long_term, 1), vec![0, 1, 2]);
}

#[test]
fn incremental_update_reuses_unchanged_entries_and_persists() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let index_path = temp.path().join("index.bin");

    let specs = vec![spec("a", 1, 10), spec("b", 1, 10)];
    let texts = std::sync::Mutex::new(vec!["needle one", "other two"]);
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let read = |slot: usize| {
        reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(texts.lock().unwrap()[slot].to_string())
    };

    let index = build_or_update(&index_path, &specs, &read).expect("build");
    assert_eq!(index.len(), 2);
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(index.candidate_slots(&["needle".to_string()], 1), vec![0]);

    // Change only file b; a must not be re-read.
    texts.lock().unwrap()[1] = "needle three";
    let specs = vec![spec("a", 1, 10), spec("b", 2, 12)];
    let index = build_or_update(&index_path, &specs, &read).expect("update");
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(
        index.candidate_slots(&["needle".to_string()], 1),
        vec![0, 1]
    );

    // Round-trip through disk (bypass in-memory cache with a fresh load).
    let loaded = TokenHashIndex::load(&index_path).expect("load");
    assert!(loaded.matches_specs(&specs));
    assert_eq!(
        loaded.candidate_slots(&["needle".to_string()], 1),
        vec![0, 1]
    );
}

#[test]
fn unreadable_files_stay_candidates() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let index_path = temp.path().join("index.bin");
    let specs = vec![spec("gone", 5, 5)];
    let index = build_or_update(&index_path, &specs, &|_| None).expect("build");
    assert_eq!(index.candidate_slots(&["anything".to_string()], 1), vec![0]);
}

/// Bloom filters must never produce false negatives: every inserted token
/// must be reported present, across a range of set sizes.
#[test]
fn bloom_has_no_false_negatives() {
    for count in [1usize, 3, 64, 1000, 20_000] {
        let hashes: Vec<u32> = (0..count as u32)
            .map(|i| hash_token(&format!("token-{i}")))
            .collect();
        let bloom = TokenBloom::from_hashes(&hashes);
        for hash in &hashes {
            assert!(bloom.contains(*hash), "false negative at set size {count}");
        }
    }
}

/// The false-positive rate at the configured sizing must stay near the
/// design point (~2-3%), well under 10% even with collision noise.
#[test]
fn bloom_false_positive_rate_is_bounded() {
    let hashes: Vec<u32> = (0..10_000u32)
        .map(|i| hash_token(&format!("present-{i}")))
        .collect();
    let bloom = TokenBloom::from_hashes(&hashes);
    let mut false_positives = 0usize;
    const PROBES: usize = 20_000;
    for i in 0..PROBES {
        if bloom.contains(hash_token(&format!("absent-{i}"))) {
            false_positives += 1;
        }
    }
    let rate = false_positives as f64 / PROBES as f64;
    assert!(
        rate < 0.10,
        "bloom false-positive rate {rate:.3} exceeds bound (sizing regression?)"
    );
}

/// The Bloom representation must be materially smaller than the exact
/// 4-bytes/token encoding it replaced. This is the memory win this change
/// exists for; fail if sizing regresses past half the old cost.
#[test]
fn bloom_is_smaller_than_exact_token_sets() {
    let token_count = 50_000usize;
    let hashes: Vec<u32> = (0..token_count as u32)
        .map(|i| hash_token(&format!("tok-{i}")))
        .collect();
    let bloom = TokenBloom::from_hashes(&hashes);
    let bloom_bytes = bloom.bits.len() * 8;
    let exact_bytes = hashes.len() * 4;
    assert!(
        bloom_bytes * 2 <= exact_bytes,
        "bloom {bloom_bytes}B should be at most half of exact {exact_bytes}B"
    );
}

/// approx_resident_bytes must reflect the dominant cost (filter bits).
#[test]
fn approx_resident_bytes_tracks_filter_size() {
    let texts = ["alpha beta gamma delta", "tiny"];
    let specs: Vec<IndexFileSpec> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| spec(&format!("f{i}"), 1, text.len() as u64))
        .collect();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let index = build_or_update(&temp.path().join("index.bin"), &specs, &|slot| {
        Some(texts[slot].to_string())
    })
    .expect("build");
    let bytes = index.approx_resident_bytes();
    let min_expected: usize = index
        .entries
        .iter()
        .map(|entry| entry.tokens.bits.len() * 8)
        .sum();
    assert!(
        bytes >= min_expected,
        "{bytes} < filter bits {min_expected}"
    );
}
