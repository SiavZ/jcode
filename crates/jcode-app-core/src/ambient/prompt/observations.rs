// Purpose: Gather memory graph health, ambient feedback memories and recently updated sessions as inputs for the ambient system prompt.
// Invariants: Reads at most five recent transcripts, prefilters session files by mtime and returns at most twenty non-debug sessions newest first.
// Outbound module/file tree:
// crates/jcode-app-core/src/ambient/prompt/observations.rs
// ├── crates/jcode-app-core/src/ambient/prompt.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory_graph.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

/// Gather memory graph health stats from the MemoryManager.
pub fn gather_memory_graph_health(
    memory_manager: &crate::memory::MemoryManager,
) -> MemoryGraphHealth {
    let mut health = MemoryGraphHealth::default();

    // Accumulate stats from project + global graphs
    for graph in [
        memory_manager.load_project_graph(),
        memory_manager.load_global_graph(),
    ]
    .into_iter()
    .flatten()
    {
        let active_count = graph.memories.values().filter(|m| m.active).count();
        let inactive_count = graph.memories.values().filter(|m| !m.active).count();
        health.total += graph.memories.len();
        health.active += active_count;
        health.inactive += inactive_count;

        // Low confidence: effective confidence < 0.1
        health.low_confidence += graph
            .memories
            .values()
            .filter(|m| m.active && m.effective_confidence() < 0.1)
            .count();

        // Missing embeddings
        health.missing_embeddings += graph
            .memories
            .values()
            .filter(|m| m.active && m.embedding.is_none())
            .count();

        // Count contradiction edges
        for edges in graph.edges.values() {
            for edge in edges {
                if matches!(edge.kind, crate::memory_graph::EdgeKind::Contradicts) {
                    health.contradictions += 1;
                }
            }
        }

        // Use last_cluster_update as a proxy for last consolidation
        if let Some(ts) = graph.metadata.last_cluster_update {
            match health.last_consolidation {
                Some(existing) if ts > existing => health.last_consolidation = Some(ts),
                None => health.last_consolidation = Some(ts),
                _ => {}
            }
        }
    }

    // Contradicts edges are bidirectional, so divide by 2
    health.contradictions /= 2;

    // Duplicate candidates would require embedding similarity scan;
    // placeholder for now — ambient agent will discover them during its cycle.
    health.duplicate_candidates = 0;

    health
}

/// Gather feedback memories relevant to ambient mode.
///
/// Pulls from two sources:
/// 1. Recent ambient transcripts (summaries of past cycles)
/// 2. Memory graph entries tagged "ambient" or "system"
///
/// Returns formatted strings for inclusion in the ambient system prompt.
pub fn gather_feedback_memories(memory_manager: &crate::memory::MemoryManager) -> Vec<String> {
    let mut feedback = Vec::new();

    // --- Source 1: Recent ambient transcripts ---
    let transcripts_dir = match crate::storage::jcode_dir() {
        Ok(d) => d.join("ambient").join("transcripts"),
        Err(_) => return feedback,
    };

    if transcripts_dir.exists()
        && let Ok(dir) = std::fs::read_dir(&transcripts_dir)
    {
        let mut files: Vec<_> = dir.flatten().collect();
        // Sort by filename descending (most recent first)
        files.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
        // Only look at the last 5 transcripts
        files.truncate(5);

        for entry in files {
            if let Ok(content) = std::fs::read_to_string(entry.path())
                && let Ok(transcript) =
                    serde_json::from_str::<crate::safety::AmbientTranscript>(&content)
            {
                let status = format!("{:?}", transcript.status);
                let summary = transcript.summary.as_deref().unwrap_or("no summary");
                let age = format_duration_rough(Utc::now() - transcript.started_at);
                feedback.push(format!(
                    "Past cycle ({} ago, {}): {} memories modified, {} compactions — {}",
                    age,
                    status.to_lowercase(),
                    transcript.memories_modified,
                    transcript.compactions,
                    summary,
                ));
            }
        }
    }

    // --- Source 2: Memory graph entries tagged "ambient" or "system" ---
    for graph in [
        memory_manager.load_project_graph(),
        memory_manager.load_global_graph(),
    ]
    .into_iter()
    .flatten()
    {
        for memory in graph.memories.values() {
            if !memory.active {
                continue;
            }
            let has_ambient_tag = memory.tags.iter().any(|t| t == "ambient" || t == "system");
            if has_ambient_tag {
                feedback.push(format!("Memory [{}]: {}", memory.id, memory.content));
            }
        }
    }

    feedback
}

/// Gather recent sessions since a given timestamp.
pub fn gather_recent_sessions(since: Option<DateTime<Utc>>) -> Vec<RecentSessionInfo> {
    let sessions_dir = match crate::storage::jcode_dir() {
        Ok(d) => d.join("sessions"),
        Err(_) => return Vec::new(),
    };
    if !sessions_dir.exists() {
        return Vec::new();
    }

    let cutoff = since.unwrap_or_else(|| Utc::now() - chrono::Duration::hours(24));

    // Pre-filter candidate session files by filesystem mtime BEFORE loading and
    // parsing them. The sessions directory can hold tens of thousands of files;
    // fully parsing every one via Session::load just to drop those older than
    // the cutoff is O(all_sessions * parse). A session updated after the cutoff
    // has a recent mtime, so we keep only files whose mtime is at or after the
    // cutoff (minus a small margin for clock/write skew), then load newest-first
    // and stop once we have enough recent sessions.
    const RECENT_SESSION_LIMIT: usize = 20;
    let mtime_cutoff = cutoff - chrono::Duration::hours(1);

    let mut candidates: Vec<(std::path::PathBuf, std::time::SystemTime)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&sessions_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.extension().map(|e| e == "json").unwrap_or(false) {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
                // If we can't read mtime, keep the file as a candidate so we
                // don't silently drop a possibly-recent session.
                candidates.push((path, std::time::SystemTime::UNIX_EPOCH));
                continue;
            };
            let modified_dt: DateTime<Utc> = modified.into();
            if modified_dt < mtime_cutoff {
                continue;
            }
            candidates.push((path, modified));
        }
    }
    // Newest files first so we can stop early once we have enough.
    candidates.sort_by(|a, b| b.1.cmp(&a.1));

    let mut recent = Vec::new();
    // Load somewhat more than the final limit by mtime so the subsequent
    // id-based sort/truncate picks the true most-recent set even when file
    // mtime order and id (timestamp) order disagree near the boundary, while
    // still bounding work far below "load every session file".
    let load_budget = RECENT_SESSION_LIMIT
        .saturating_mul(4)
        .max(RECENT_SESSION_LIMIT);
    let mut loaded = 0usize;
    for (path, _modified) in candidates {
        if loaded >= load_budget {
            break;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && let Ok(session) = crate::session::Session::load(stem)
        {
            loaded += 1;
            // Skip debug sessions
            if session.is_debug {
                continue;
            }
            // Only include sessions updated after cutoff
            if session.updated_at < cutoff {
                continue;
            }
            let duration = (session.updated_at - session.created_at)
                .num_seconds()
                .max(0);
            let extraction = if session.messages.is_empty() {
                "no messages"
            } else {
                // Heuristic: if session closed normally, assume extracted
                match &session.status {
                    crate::session::SessionStatus::Closed => "extracted",
                    crate::session::SessionStatus::Crashed { .. } => "missed",
                    crate::session::SessionStatus::Active => "in progress",
                    _ => "unknown",
                }
            };
            recent.push(RecentSessionInfo {
                id: session.id.clone(),
                status: session.status.display().to_string(),
                topic: session.display_title().map(ToOwned::to_owned),
                duration_secs: duration,
                extraction_status: extraction.to_string(),
            });
        }
    }

    // Sort by most recent first (id embeds a timestamp).
    recent.sort_by(|a, b| b.id.cmp(&a.id));
    recent.truncate(RECENT_SESSION_LIMIT);
    recent
}
