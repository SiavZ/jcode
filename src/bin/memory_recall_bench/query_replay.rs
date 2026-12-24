// Purpose: Replay saved sessions into query windows and read them back.
// Invariants: Sessions are read only.
// Outbound module/file tree:
// src/bin/memory_recall_bench/query_replay.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// └── src/bin/memory_recall_bench/corpus.rs
use super::corpus::Corpus;
use super::{bench_root, dirs_home, parse_kv};
use anyhow::{Context, Result};
use jcode::memory::format_context_for_relevance;
use jcode::session::Session;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------------- Query generation (replay sessions) ----------------

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct QueryRecord {
    pub(super) qid: String,
    pub(super) session: String,
    pub(super) turn: usize,
    pub(super) query: String,
    /// Memories whose `source` == this session (excluded from gold to avoid
    /// extraction leakage).
    pub(super) origin_memory_ids: Vec<String>,
}

pub(super) fn cmd_queries(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let graph_file = opts.get("corpus").cloned().unwrap_or_else(|| {
        bench_root()
            .join("corpus/projects/7fe469b5e6e471c1.json")
            .display()
            .to_string()
    });
    let sessions_dir = opts
        .get("sessions")
        .cloned()
        .unwrap_or_else(|| format!("{}/.jcode/sessions", dirs_home().display()));
    let max_sessions: usize = opts
        .get("max_sessions")
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let per_session: usize = opts
        .get("per_session")
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let working_dir_filter = opts.get("working_dir").cloned();

    let corpus = Corpus::load_graph_file(Path::new(&graph_file))?;
    // Map source-session -> memory ids, for leakage exclusion.
    let mut by_source: HashMap<String, Vec<String>> = HashMap::new();
    for m in &corpus.memories {
        if let Some(src) = &m.source {
            by_source.entry(src.clone()).or_default().push(m.id.clone());
        }
    }

    // Pick recent sessions (optionally filtered by working_dir).
    let mut sessions: Vec<(PathBuf, std::time::SystemTime)> = std::fs::read_dir(&sessions_dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with("session_"))
                    .unwrap_or(false)
        })
        .filter_map(|p| {
            let mtime = std::fs::metadata(&p).ok()?.modified().ok()?;
            Some((p, mtime))
        })
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.1));

    let out_path = bench_root().join("labels/queries.jsonl");
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = String::new();
    let mut count = 0usize;
    let mut used_sessions = 0usize;

    for (path, _) in sessions {
        if used_sessions >= max_sessions {
            break;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let session: Session = match serde_json::from_slice(&bytes) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if let Some(filter) = &working_dir_filter
            && session.working_dir.as_deref() != Some(filter.as_str())
        {
            continue;
        }
        let sid = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let origin_ids = by_source.get(&sid).cloned().unwrap_or_default();

        let messages: Vec<_> = session.messages.iter().map(|m| m.to_message()).collect();
        // Sample turns: user messages spread through the session.
        let user_turns: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| matches!(m.role, jcode::message::Role::User))
            .map(|(i, _)| i)
            // Skip the first two user turns: they are dominated by the session
            // bootstrap (system reminder + opening ask) and carry little
            // working context to retrieve against.
            .skip(2)
            .collect();
        if user_turns.is_empty() {
            continue;
        }
        let step = (user_turns.len() / per_session).max(1);
        let mut taken = 0;
        // Start sampling from the middle so we capture turns with accumulated
        // working context rather than only the earliest turns.
        let start = step / 2;
        for &turn in user_turns.iter().skip(start).step_by(step) {
            if taken >= per_session {
                break;
            }
            // Reconstruct the live query window exactly as production would.
            let window = &messages[..=turn];
            let query = format_context_for_relevance(window);
            if query.len() < 30 {
                continue;
            }
            out.push_str(&serde_json::to_string(&QueryRecord {
                qid: format!("q{:05}", count),
                session: sid.clone(),
                turn,
                query,
                origin_memory_ids: origin_ids.clone(),
            })?);
            out.push('\n');
            count += 1;
            taken += 1;
        }
        if taken > 0 {
            used_sessions += 1;
        }
    }

    std::fs::write(&out_path, out)?;
    println!(
        "Wrote {} queries from {} sessions -> {}",
        count,
        used_sessions,
        out_path.display()
    );
    Ok(())
}

pub(super) fn read_queries() -> Result<Vec<QueryRecord>> {
    let path = bench_root().join("labels/queries.jsonl");
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {} (run `queries` first)", path.display()))?;
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}
