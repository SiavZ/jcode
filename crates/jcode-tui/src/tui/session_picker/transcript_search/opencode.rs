// Purpose: Search one OpenCode SQLite session without sharing path-only transcript caches.
// Invariants: Use role and part type when streaming, stop on cancellation and route ordinary files through the shared scanners.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
//! Session-scoped SQLite scans bypass the path-only JSON caches.

use super::*;

fn stream<S: source::Sink>(path: &Path, id: &str, sink: &mut S, cancel: &AtomicBool) {
    let result = crate::opencode_db::visit_search_parts(
        path,
        id,
        || cancel.load(Ordering::Relaxed),
        |role, kind, json| {
            let source = match kind {
                "reasoning" => Source::Thinking,
                "tool" => Source::ToolInput,
                _ => source::message_role_source(role),
            };
            let result = source::Walk {
                sink: &mut *sink,
                source,
            }
            .deserialize(&mut serde_json::Deserializer::from_str(json));
            match result {
                Ok(()) => true,
                // Sink errors signal a complete match or cancellation.
                Err(error) if error.is_data() => false,
                Err(error) => {
                    crate::logging::debug(&format!("Skipping OpenCode search part: {error}"));
                    true
                }
            }
        },
    );
    if let Err(error) = result {
        crate::logging::debug(&format!("Cannot search OpenCode session {id}: {error}"));
    }
}

impl Entry {
    pub(super) fn has_transcript(&self) -> bool {
        self.opencode_db.is_some() || !self.paths.is_empty()
    }

    pub(super) fn cached_scan(
        &self,
        tokens: &[String],
        prior: &[Option<Source>],
        cancel: &AtomicBool,
        fuzzy: bool,
        scores: &mut WordScores,
    ) -> Option<Option<Evidence>> {
        if self.opencode_db.is_some() {
            return None;
        }
        cached_paths_scan_with_scores(&self.paths, tokens, prior, cancel, fuzzy, scores)
    }

    pub(super) fn scan(
        &self,
        tokens: &[String],
        prior: &[Option<Source>],
        cancel: &AtomicBool,
        mode: ScanMode,
        scores: &mut WordScores,
    ) -> Option<Evidence> {
        let Some((path, id)) = &self.opencode_db else {
            return scan_paths_with_scores(&self.paths, tokens, prior, cancel, mode, scores);
        };
        let mut scan = Scan::new(tokens, prior, cancel, mode, scores);
        stream(path, id, &mut scan, cancel);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        scan.evidence()
    }

    pub(super) fn phrase_rank(&self, phrase: &PhraseQuery, cancel: &AtomicBool) -> usize {
        let Some((path, id)) = &self.opencode_db else {
            return user_prompt_phrase_rank(&self.paths, phrase, cancel);
        };
        let mut sink = PhraseSink {
            phrase,
            best: 0,
            cancel,
        };
        stream(path, id, &mut sink, cancel);
        sink.best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_sqlite_stream_preserves_sources_independent_of_json_key_order() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("opencode.db");
        let f = crate::opencode_db::fixture::Fixture::create(&path);
        f.session("s", None, "Conversation", "/tmp/sqlite", "p", "m", 1000, None)
         .message("s", "m", "user", 100)
         .text("s", "m", "a_user", "userneedle")
         .part("s", "m", "b_reasoning", serde_json::json!({"text":"thinkingneedle", "type":"reasoning"}))
         .part("s", "m", "c_tool", serde_json::json!({"state":{"input":{"q":"inputneedle", "role":"user"}, "output":"outputneedle"},"type":"tool"}));
        let mut buckets = source::SourceBuckets::default();
        stream(
            &path,
            "s",
            &mut source::BucketSink {
                buckets: &mut buckets,
                total: 12000,
            },
            &AtomicBool::new(false),
        );
        let mut index = String::new();
        buckets.render(&mut index);
        for (needle, expected) in [
            ("userneedle", Source::User),
            ("thinkingneedle", Source::Thinking),
            ("inputneedle", Source::ToolInput),
            ("outputneedle", Source::ToolOutput),
        ] {
            assert_eq!(
                source::metadata_sources(&[], &index, &[needle.into()])[0],
                Some(expected),
                "{needle}: {index:?}"
            );
        }
    }
}
