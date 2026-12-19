// Purpose: Exercise successful edit deduplication, migration, concurrent recording and cache invalidation.
// Invariants: Keep per-session counters independent and leave malformed or oversized inputs unknown.
// Outbound module/file tree:
// crates/jcode-harness-api/src/edit_stats/tests.rs
// ├── crates/jcode-harness-api/src/edit_stats.rs
// ├── crates/jcode-harness-api/src/events/payloads.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use serde_json::json;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "jcode-edit-stats-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, value: Value) {
        std::fs::write(self.0.join(name), value.to_string()).unwrap();
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pair(id: &str, tool: &str, output: &str, error: bool) -> Vec<Value> {
    vec![
        json!({"content":[{"type":"tool_use","id":id,"name":tool,"input":{"patch_text":"+proposed"}}]}),
        json!({"content":[{"type":"tool_result","tool_use_id":id,"content":output,"is_error":error}]}),
    ]
}
fn session(id: &str) -> SessionInfo {
    serde_json::from_value(json!({"session_id":id,"status":"idle"})).unwrap()
}
#[test]
fn schema_is_additive_and_roundtrips() {
    let mut session = session("a");
    assert!(session.edit_stats.is_none());
    assert!(
        serde_json::to_value(&session)
            .unwrap()
            .get("edit_stats")
            .is_none()
    );
    session.edit_stats = Some(SessionEditStats {
        added: 7,
        removed: 2,
        approximate: true,
    });
    let decoded: SessionInfo =
        serde_json::from_value(serde_json::to_value(&session).unwrap()).unwrap();
    assert_eq!(decoded.edit_stats, session.edit_stats);
}
#[test]
fn legacy_counts_success_only_deduplicates_and_marks_estimates() {
    let mut messages = pair(
        "a",
        "functions.edit",
        "Edited f: replaced 20 occurrence(s)\n1- old\n1+ new\n... (diff truncated)",
        false,
    );
    messages.extend(pair("b", "write", "Created f\n1+ failed", true));
    messages.extend(pair("c", "bash", "Edited f\n1+ shell output", false));
    messages.extend(pair(
        "d",
        "apply_patch",
        "✓ a: modified\n1- a\n1+ b\n✗ b: failed\n1+ error excerpt",
        false,
    ));
    messages.extend(pair(
        "e",
        "multiedit",
        "Edited f\nApplied:\n  ✓ one\nDiff:\n1+ ok",
        false,
    ));
    messages.push(messages[1].clone());
    messages.push(json!({"content":[{"type":"tool_use","name":"apply_patch","id":"proposed","input":{"patch_text":"1+ proposed"}}]}));
    assert_eq!(
        count_legacy_messages(&messages),
        SessionEditStats {
            added: 3,
            removed: 2,
            approximate: true
        }
    );
}
#[test]
fn legacy_batch_matches_only_completed_subcalls() {
    let messages = vec![serde_json::json!({"content":[
        {"type":"tool_use","id":"batch1","name":"batch","input":{"tool_calls":[{"tool":"edit"},{"tool":"write"},{"tool":"bash"}]}},
        {"type":"tool_result","tool_use_id":"batch1","is_error":false,"content":"--- [1] edit ---\nEdited a\n1- old\n1+ new\n\n--- [2] write ---\nError: denied\n1+ never\n\n--- [3] bash ---\nCreated f\n1+ not a file tool\n\nCompleted: 2 succeeded, 1 failed"}
    ]})];
    assert_eq!(
        count_legacy_messages(&messages),
        SessionEditStats {
            added: 1,
            removed: 1,
            approximate: true
        }
    );
}

#[test]
fn snapshot_and_journal_are_combined_without_duplicate_results() {
    let temp = Temp::new();
    let messages = pair("a", "write", "Created f\n1+ a", false);
    temp.write("a.json", json!({"messages":[messages[0]],"parent_id":null}));
    temp.write(
        "a.journal.jsonl",
        json!({"append_messages":[messages[1],messages[1]]}),
    );
    assert_eq!(legacy_stats(&temp.0, "a").unwrap().added, 1);
    temp.write("fork.json", json!({"parent_id":"a","messages":messages}));
    assert!(legacy_stats(&temp.0, "fork").is_none());
    std::fs::write(temp.0.join("a.journal.jsonl"), b"{incomplete").unwrap();
    assert!(legacy_stats(&temp.0, "a").is_none());
}
#[test]
fn durable_counters_isolate_sessions_and_survive_transcript_changes() {
    let temp = Temp::new();
    temp.write("a.json", json!({"messages":[]}));
    let delta = SessionEditStats {
        added: 100,
        removed: 20,
        approximate: false,
    };
    record_session_edit(&temp.0, "a", delta).unwrap();
    record_session_edit(&temp.0, "a", delta).unwrap();
    record_session_edit(&temp.0, "b", SessionEditStats::default()).unwrap();
    temp.write(
        "a.json",
        json!({"messages":[],"compaction":{"summary":"compacted"}}),
    );
    let mut sessions = [session("a"), session("b")];
    enrich_sessions_from_edit_stats(&mut sessions, &temp.0);
    assert_eq!(
        sessions[0].edit_stats,
        Some(SessionEditStats {
            added: 200,
            removed: 40,
            approximate: false
        })
    );
    assert_eq!(sessions[1].edit_stats, Some(SessionEditStats::default()));
    assert!(!temp.0.join("a.edits.json").exists());
    assert!(record_session_edit(&temp.0, "../bad", delta).is_err());
}
#[test]
fn migration_baseline_is_counted_once_and_remains_approximate() {
    let temp = Temp::new();
    temp.write(
        "a.json",
        json!({"messages":pair("old", "write", "Created f\n1+ a", false)}),
    );
    let delta = SessionEditStats {
        added: 10,
        ..Default::default()
    };
    record_session_edit(&temp.0, "a", delta).unwrap();
    record_session_edit(&temp.0, "a", delta).unwrap();
    let mut sessions = [session("a")];
    enrich_sessions_from_edit_stats(&mut sessions, &temp.0);
    assert_eq!(
        sessions[0].edit_stats,
        Some(SessionEditStats {
            added: 21,
            removed: 0,
            approximate: true
        })
    );
}
#[test]
fn concurrent_recorders_do_not_lose_updates() {
    let temp = Temp::new();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..10 {
                    record_session_edit(
                        &temp.0,
                        "a",
                        SessionEditStats {
                            added: 1,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                }
            });
        }
    });
    let mut sessions = [session("a")];
    enrich_sessions_from_edit_stats(&mut sessions, &temp.0);
    assert_eq!(sessions[0].edit_stats.unwrap().added, 80);
}
#[test]
fn background_cache_invalidates_and_api_values_win() {
    let temp = Temp::new();
    temp.write(
        "a.json",
        json!({"messages":pair("a", "write", "Created f\n1+ a", false)}),
    );
    fn wait(temp: &Temp, added: u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let mut sessions = [session("a")];
            enrich_sessions_from_edit_stats(&mut sessions, &temp.0);
            if sessions[0]
                .edit_stats
                .is_some_and(|stats| stats.added == added)
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "cache did not refresh"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    wait(&temp, 1);
    temp.write(
        "a.journal.jsonl",
        json!({"append_messages":pair("b", "write", "Created g\n1+ b\n2+ c", false)}),
    );
    wait(&temp, 3);
    let mut sessions = [session("a")];
    sessions[0].edit_stats = Some(SessionEditStats::default());
    enrich_sessions_from_edit_stats(&mut sessions, &temp.0);
    assert_eq!(sessions[0].edit_stats, Some(SessionEditStats::default()));
}
#[test]
fn malformed_and_oversized_records_stay_unknown() {
    let temp = Temp::new();
    std::fs::write(temp.0.join("bad.json"), b"bad json").unwrap();
    assert!(legacy_stats(&temp.0, "bad").is_none());
    let file = std::fs::File::create(temp.0.join("large.json")).unwrap();
    file.set_len(MAX_LEGACY_BYTES + 1).unwrap();
    assert!(legacy_stats(&temp.0, "large").is_none());
}
