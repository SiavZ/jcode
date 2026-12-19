// Purpose: Validate scoped selections on publication and again when consuming a queued prompt.
// Invariants: Reject stale, changed, ambiguous or duplicate payloads before marking their IDs injected.
// Outbound module/file tree:
// crates/jcode-base/src/memory/pending/delivery.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/memory_log.rs
// └── crates/jcode-base/src/memory_types.rs
// Inbound consuming file tree:
// crates/jcode-base/src/memory/pending/delivery.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/memory/pending/scoped_tests.rs
// ├── crates/jcode-base/src/memory/pending_tests.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/memory_agent.rs
// └── crates/jcode-base/src/memory_agent_tests.rs
use super::*;
use crate::memory_types::{MemoryEntry, format_relevant_prompt};

/// Take pending memory if available and fresh for the given session.
pub fn take_pending_memory(session_id: &str) -> Option<PendingMemory> {
    take_pending_memory_inner(session_id, None)
}

/// Take pending memory only for the exact current project binding. None means
/// global-only, never the process cwd. Validation happens before dedup or IDs
/// are marked injected, and failed payloads are removed rather than recycled.
pub fn take_pending_memory_for_project(
    session_id: &str,
    project_dir: Option<&str>,
) -> Option<PendingMemory> {
    take_pending_memory_inner(session_id, Some(project_dir))
}

fn take_pending_memory_inner(
    session_id: &str,
    expected_project: Option<Option<&str>>,
) -> Option<PendingMemory> {
    let queued = {
        let mut guard = PENDING_MEMORY.lock().ok()?;
        guard.as_mut()?.remove(session_id)?
    };
    if let Some(expected) = expected_project
        && queued
            .binding
            .as_ref()
            .map(|binding| binding.project_dir.as_deref())
            != Some(expected)
    {
        crate::memory_log::log_pending_discarded(session_id, "project binding changed or missing");
        return None;
    }
    if !queued.pending.is_fresh() {
        crate::memory_log::log_pending_discarded(session_id, "stale (>120s)");
        return None;
    }
    if let Some(binding) = &queued.binding {
        let valid =
            snapshot_selected_memories(binding.project_dir.as_deref(), &queued.pending.memory_ids)
                .is_ok_and(|(current, _)| current == binding.snapshots);
        if !valid {
            crate::memory_log::log_pending_discarded(
                session_id,
                "selected memory changed, forgotten, or unreadable",
            );
            return None;
        }
    }
    let pending = queued.pending;

    // If every memory in this payload is still fresh in the session's
    // injected set, the model already knows all of it; do not re-inject
    // just because formatting or ranking shifted slightly.
    if !pending.memory_ids.is_empty()
        && pending
            .memory_ids
            .iter()
            .all(|id| is_memory_injected(session_id, id))
    {
        crate::memory_log::log_pending_discarded(
            session_id,
            "all memories already known to session",
        );
        return None;
    }

    let sig = prompt_signature(&pending.prompt);
    if let Ok(mut last_guard) = LAST_INJECTED_PROMPT_SIGNATURE.lock() {
        let sig_map = last_guard.get_or_insert_with(HashMap::new);
        if let Some((last_sig, last_at)) = sig_map.get(session_id)
            && *last_sig == sig
            && last_at.elapsed().as_secs() < MEMORY_REPEAT_SUPPRESSION_SECS
        {
            crate::memory_log::log_pending_discarded(session_id, "duplicate suppressed");
            return None;
        }
        sig_map.insert(session_id.to_string(), (sig, Instant::now()));
    }

    if !pending.memory_ids.is_empty() {
        let pending_set = memory_set(&pending.memory_ids);
        if let Ok(mut last_guard) = LAST_INJECTED_MEMORY_SET.lock() {
            let set_map = last_guard.get_or_insert_with(HashMap::new);
            if let Some((last_set, last_at)) = set_map.get(session_id) {
                let overlap = memory_overlap_ratio(last_set, &pending_set);
                if overlap >= MEMORY_SET_OVERLAP_SUPPRESSION_RATIO
                    && last_at.elapsed().as_secs() < MEMORY_SET_REPEAT_SUPPRESSION_SECS
                {
                    crate::memory_log::log_pending_discarded(
                        session_id,
                        "overlapping memory set suppressed",
                    );
                    return None;
                }
            }
            set_map.insert(session_id.to_string(), (pending_set, Instant::now()));
        }
    }

    if !pending.memory_ids.is_empty() {
        mark_memories_injected(session_id, &pending.memory_ids);
    }

    crate::memory_log::log_pending_consumed(
        session_id,
        pending.count,
        pending.computed_at.elapsed().as_millis() as u64,
        pending.prompt.chars().count(),
    );

    Some(pending)
}

/// Store a pending memory result for the given session.
pub fn set_pending_memory(session_id: &str, prompt: String, count: usize) {
    set_pending_memory_with_ids(session_id, prompt, count, Vec::new());
}

/// Store a pending memory result with associated memory IDs for dedup tracking.
pub fn set_pending_memory_with_ids(
    session_id: &str,
    prompt: String,
    count: usize,
    memory_ids: Vec<String>,
) {
    set_pending_memory_with_ids_and_display(session_id, prompt, count, memory_ids, None);
}

/// Store a pending memory result with associated memory IDs and optional display-only content.
pub fn set_pending_memory_with_ids_and_display(
    session_id: &str,
    prompt: String,
    count: usize,
    memory_ids: Vec<String>,
    display_prompt: Option<String>,
) {
    store_pending_memory(session_id, prompt, count, memory_ids, display_prompt, None);
}

/// Publish a result bound to the selected project and its current memory
/// content. Verify the canonical prompt too, closing the race where a fact was
/// edited during the async judge call, before this publication could snapshot it.
pub fn set_pending_memory_for_project(
    session_id: &str,
    prompt: String,
    count: usize,
    memory_ids: Vec<String>,
    display_prompt: Option<String>,
    project_dir: Option<&str>,
) {
    publish_scoped_memory(
        session_id,
        prompt,
        count,
        memory_ids,
        display_prompt,
        project_dir,
        None,
    );
}

/// Automatic publishers must retain the entries actually judged by Jev. A
/// canonical prompt alone cannot detect tags-only edits while inference was in
/// flight, because tags are model input but not part of the rendered prompt.
pub(crate) fn set_pending_memory_for_project_with_selection(
    session_id: &str,
    prompt: String,
    count: usize,
    selected_entries: &[MemoryEntry],
    display_prompt: Option<String>,
    project_dir: Option<&str>,
) {
    let memory_ids = selected_entries
        .iter()
        .map(|entry| entry.id.clone())
        .collect();
    publish_scoped_memory(
        session_id,
        prompt,
        count,
        memory_ids,
        display_prompt,
        project_dir,
        Some(selected_entries),
    );
}

fn publish_scoped_memory(
    session_id: &str,
    prompt: String,
    count: usize,
    memory_ids: Vec<String>,
    display_prompt: Option<String>,
    project_dir: Option<&str>,
    selected_entries: Option<&[MemoryEntry]>,
) {
    let Ok((snapshots, entries)) = snapshot_selected_memories(project_dir, &memory_ids) else {
        crate::memory_log::log_pending_discarded(
            session_id,
            "cannot validate selected memory at publication",
        );
        return;
    };
    if let Some(selected) = selected_entries {
        let matches_selection = selected.len() == memory_ids.len()
            && selected.iter().zip(&memory_ids).all(|(entry, id)| {
                entry.id == *id
                    && entry.active
                    && entry.superseded_by.is_none()
                    && semantic_signature(entry).is_ok_and(|signature| {
                        snapshots
                            .get(id)
                            .is_some_and(|current| current.signature == signature)
                    })
            });
        if !matches_selection {
            crate::memory_log::log_pending_discarded(
                session_id,
                "selected memory metadata changed during relevance evaluation",
            );
            return;
        }
    }
    if format_relevant_prompt(&entries, entries.len())
        .as_deref()
        .map(str::trim)
        != Some(prompt.trim())
    {
        crate::memory_log::log_pending_discarded(
            session_id,
            "selected memory changed before publication",
        );
        return;
    }
    store_pending_memory(
        session_id,
        prompt,
        count,
        memory_ids,
        display_prompt,
        Some(PendingBinding {
            project_dir: project_dir.map(str::to_owned),
            snapshots,
        }),
    );
}

fn store_pending_memory(
    session_id: &str,
    prompt: String,
    count: usize,
    memory_ids: Vec<String>,
    display_prompt: Option<String>,
    binding: Option<PendingBinding>,
) {
    crate::memory_log::log_pending_prepared(session_id, &prompt, count, &memory_ids);

    if let Ok(mut guard) = PENDING_MEMORY.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        let new_sig = prompt_signature(&prompt);
        let new_memory_set = memory_set(&memory_ids);

        if let Some(existing) = map.get(session_id)
            && existing.pending.is_fresh()
            && existing.binding == binding
        {
            let existing_sig = prompt_signature(&existing.pending.prompt);
            let overlap =
                memory_overlap_ratio(&memory_set(&existing.pending.memory_ids), &new_memory_set);
            if existing_sig == new_sig || overlap >= MEMORY_SET_OVERLAP_SUPPRESSION_RATIO {
                crate::memory_log::log_pending_discarded(
                    session_id,
                    "similar pending payload already queued",
                );
                return;
            }
        }

        map.insert(
            session_id.to_string(),
            QueuedPendingMemory {
                pending: PendingMemory {
                    prompt,
                    display_prompt,
                    computed_at: Instant::now(),
                    count,
                    memory_ids,
                },
                binding,
            },
        );
    }
}
