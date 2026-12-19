// Purpose: Exercise invalidation, append boundaries, interrupted JSONL tails, inode replacements and LRU limits.
// Invariants: Preserve whole final records and request streaming fallback for oversized inputs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn values_only_order_corrupt_records_and_snapshot_streams() {
    let cancel = AtomicBool::new(false);
    let input = b"{\"KEY\": [\"FIRST\", 42, {\"ignored\":\"SECOND\"}]}\n{broken\n{\"x\":\"THIRD\"}";
    assert_eq!(
        decode(input, true, &cancel).unwrap().0.text,
        ["first", "second", "third"]
    );
    assert_eq!(
        decode(br#"{"KEY":"ONE"} ["TWO", "\u0041"]"#, false, &cancel)
            .unwrap()
            .0
            .text,
        ["one", "two", "a"]
    );
}
#[test]
fn invalidation_reuse_deletion_and_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.json");
    let cancel = AtomicBool::new(false);
    std::fs::write(&path, r#"{"key":"FIRST"}"#).unwrap();
    let first = segments(&path, &cancel).unwrap();
    assert!(Arc::ptr_eq(&first, &segments(&path, &cancel).unwrap()));
    std::fs::write(&path, r#"{"key":"REPLACEMENT"}"#).unwrap();
    assert_eq!(&segments(&path, &cancel).unwrap().text, &["replacement"]);
    std::fs::remove_file(&path).unwrap();
    assert!(segments(&path, &cancel).is_none());
    cancel.store(true, Ordering::Relaxed);
    assert!(segments(&path, &cancel).is_none());
}
#[test]
fn journal_appends_decode_only_new_whole_records() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.journal.jsonl");
    let cancel = AtomicBool::new(false);
    std::fs::write(&path, "{\"t\":\"ONE\"}\n").unwrap();
    let first = segments(&path, &cancel).unwrap();
    assert_eq!(&first.text, &["one"]);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    // A torn record is left for the next decode.
    file.write_all(b"{\"t\":\"TWO\"}\n{\"t\":\"TH").unwrap();
    file.flush().unwrap();
    assert_eq!(&segments(&path, &cancel).unwrap().text, &["one", "two"]);
    file.write_all(b"REE\"}\n").unwrap();
    file.flush().unwrap();
    let last = segments(&path, &cancel).unwrap();
    assert_eq!(&last.text, &["one", "two", "three"]);
    // Unchanged file reuses the published entry.
    assert!(Arc::ptr_eq(&last, &segments(&path, &cancel).unwrap()));
    // A rewrite (not an append) decodes from scratch.
    std::fs::remove_file(&path).unwrap();
    std::fs::write(
        &path,
        "{\"t\":\"FRESH\"}\n{\"t\":\"FILE\"}\n{\"t\":\"HERE\"}\n",
    )
    .unwrap();
    assert_eq!(
        &segments(&path, &cancel).unwrap().text,
        &["fresh", "file", "here"]
    );
}
#[test]
fn complete_unterminated_final_record_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("external.jsonl");
    std::fs::write(&path, "{\"t\":\"A\"}\n{\"t\":\"B\"}").unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(&segments(&path, &cancel).unwrap().text, &["a", "b"]);
}
#[test]
fn large_files_request_streaming_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.json");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(MAX_FILE as u64 + 1).unwrap();
    assert!(segments(&path, &AtomicBool::new(false)).is_none());
}

#[cfg(unix)]
#[test]
fn inode_replacement_invalidates_even_with_same_length_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    std::fs::write(&path, "\"FIRST\"").unwrap();
    let cancel = AtomicBool::new(false);
    let first = segments(&path, &cancel).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let replacement = dir.path().join("replacement");
    std::fs::write(&replacement, "\"OTHER\"").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    assert_eq!(&first.text, &["first"]);
    assert_eq!(&segments(&path, &cancel).unwrap().text, &["other"]);
}

#[test]
fn lru_and_limits() {
    let mut cache = Cache::default();
    let fp = Fingerprint {
        len: 0,
        modified: None,
        #[cfg(unix)]
        identity: (0, 0, 0, 0),
    };
    for index in 0..MAX_ENTRIES {
        cache.insert(
            Path::new(&index.to_string()),
            fp.clone(),
            Arc::new(Segments::default()),
            1,
            Boundary::default(),
        );
    }
    cache.get(Path::new("0"), Some(&fp)).unwrap();
    cache.insert(
        Path::new("extra"),
        fp.clone(),
        Arc::new(Segments::default()),
        1,
        Boundary::default(),
    );
    assert!(cache.entries.contains_key(Path::new("0")));
    assert!(!cache.entries.contains_key(Path::new("1")));
    cache.insert(
        Path::new("new"),
        fp.clone(),
        Arc::new(Segments::default()),
        MAX_TOTAL,
        Boundary::default(),
    );
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(cache.bytes, MAX_TOTAL);
    let cancel = AtomicBool::new(false);
    let input = format!(
        "[{}]",
        "\"\",".repeat(MAX_TEXT / std::mem::size_of::<String>() + 2)
    );
    assert!(decode(input.as_bytes(), false, &cancel).is_none());
}
