// Purpose: Load replay sessions by id, name or path, discover related swarm sessions, and compress dead time in timelines.
// Invariants: Try an existing path before session ids, cap tool, gap, thinking and response delays only, and preserve streaming text timing.
// Outbound module/file tree:
// crates/jcode-app-core/src/replay/loading.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use super::*;

/// Load a session by ID or path
pub fn load_session(id_or_path: &str) -> Result<Session> {
    use std::path::Path;

    // Try as file path first
    let path = Path::new(id_or_path);
    if path.exists() {
        return Session::load_from_path(path);
    }

    // Try as session ID in the sessions directory
    let sessions_dir = crate::storage::jcode_dir()?.join("sessions");
    // Try exact match
    let exact = sessions_dir.join(format!("{}.json", id_or_path));
    if exact.exists() {
        return Session::load_from_path(&exact);
    }

    // Try prefix match (session_<id>.json or session_<name>_<ts>.json)
    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.contains(id_or_path) && name.ends_with(".json") {
            return Session::load_from_path(&entry.path());
        }
    }

    anyhow::bail!(
        "Session not found: '{}'. Provide a session ID, name, or file path.",
        id_or_path
    );
}

#[derive(Debug, Clone)]
pub struct SwarmReplaySession {
    pub session: Session,
    pub timeline: Vec<TimelineEvent>,
}

pub fn load_swarm_sessions(
    seed_id_or_path: &str,
    auto_edit: bool,
) -> Result<Vec<SwarmReplaySession>> {
    let seed = load_session(seed_id_or_path)?;
    let seed_working_dir = seed.working_dir.clone();
    let lower_bound = seed.created_at - Duration::hours(6);
    let upper_bound = seed.updated_at + Duration::hours(6);

    let sessions_dir = crate::storage::jcode_dir()?.join("sessions");
    if !sessions_dir.exists() {
        return Ok(vec![SwarmReplaySession {
            timeline: maybe_auto_edit(&seed, auto_edit),
            session: seed,
        }]);
    }

    let mut all_sessions: Vec<Session> = Vec::new();
    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.extension().map(|e| e == "json").unwrap_or(false) {
            continue;
        }
        let Ok(session) = Session::load_from_path(&path) else {
            continue;
        };
        all_sessions.push(session);
    }

    let mut selected_ids: BTreeSet<String> = BTreeSet::new();
    selected_ids.insert(seed.id.clone());

    for session in &all_sessions {
        if session.id == seed.id {
            continue;
        }
        let same_working_dir =
            seed_working_dir.is_some() && session.working_dir == seed_working_dir;
        let linked_parent = session.parent_id.as_deref() == Some(seed.id.as_str())
            || seed.parent_id.as_deref() == Some(session.id.as_str())
            || (seed.parent_id.is_some() && session.parent_id == seed.parent_id);
        let overlapping_time =
            session.updated_at >= lower_bound && session.created_at <= upper_bound;
        let has_swarm_events = session.replay_events.iter().any(|evt| {
            matches!(
                evt.kind,
                StoredReplayEventKind::SwarmStatus { .. } | StoredReplayEventKind::SwarmPlan { .. }
            )
        });

        if overlapping_time && (same_working_dir || linked_parent || has_swarm_events) {
            selected_ids.insert(session.id.clone());
        }
    }

    let mut selected: Vec<Session> = all_sessions
        .into_iter()
        .filter(|session| selected_ids.contains(&session.id))
        .collect();
    if !selected.iter().any(|session| session.id == seed.id) {
        selected.push(seed.clone());
    }

    selected.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(selected
        .into_iter()
        .map(|session| {
            let timeline = maybe_auto_edit(&session, auto_edit);
            SwarmReplaySession { session, timeline }
        })
        .collect())
}

fn maybe_auto_edit(session: &Session, auto_edit: bool) -> Vec<TimelineEvent> {
    let timeline = export_timeline(session);
    if auto_edit {
        auto_edit_timeline(&timeline, &AutoEditOpts::default())
    } else {
        timeline
    }
}

#[derive(Debug, Clone)]
pub struct PaneReplayInput {
    pub session: Session,
    pub timeline: Vec<TimelineEvent>,
}

/// Auto-edit a timeline for demo-quality pacing.
///
/// Compresses dead time so the replay feels snappy:
/// - Tool call execution (tool_start → tool_done): capped to `tool_max_ms`
/// - Gaps between turns (done → next user_message): capped to `gap_max_ms`
/// - Thinking duration: capped to `think_max_ms`
/// - Streaming text and everything else: preserved as-is
pub fn auto_edit_timeline(timeline: &[TimelineEvent], opts: &AutoEditOpts) -> Vec<TimelineEvent> {
    if timeline.is_empty() {
        return vec![];
    }

    let mut out: Vec<TimelineEvent> = Vec::with_capacity(timeline.len());
    let mut time_shift: i64 = 0; // accumulated shift (negative = earlier)

    // Track tool nesting for compressing tool_start→tool_done spans
    let mut tool_depth: u32 = 0;
    let mut tool_span_start_t: Option<u64> = None;
    // Track the end of the most recent top-level tool span so we can
    // compress any long idle wait before the assistant resumes.
    let mut last_tool_done_t: Option<u64> = None;

    // Track done→user_message gaps
    let mut last_done_t: Option<u64> = None;
    // Track user_message→thinking gaps
    let mut last_user_msg_t: Option<u64> = None;

    for event in timeline {
        let orig_t = event.t;
        let mut new_t = (orig_t as i64 + time_shift).max(0) as u64;

        // If the assistant sat idle for a long time after a tool completed
        // (for example during a selfdev reload), compress that post-tool gap
        // before the next later event.
        if let Some(tool_done_t) = last_tool_done_t
            && orig_t > tool_done_t
        {
            let gap = orig_t.saturating_sub(tool_done_t);
            if gap > opts.response_delay_max_ms {
                time_shift -= (gap - opts.response_delay_max_ms) as i64;
                new_t = (orig_t as i64 + time_shift).max(0) as u64;
            }
            last_tool_done_t = None;
        }

        match &event.kind {
            TimelineEventKind::Thinking {
                duration,
                usage_unavailable,
            } => {
                // Clamp gap from done→thinking
                if let Some(done_t) = last_done_t.take() {
                    let gap = orig_t.saturating_sub(done_t);
                    if gap > opts.gap_max_ms {
                        time_shift -= (gap - opts.gap_max_ms) as i64;
                        new_t = (orig_t as i64 + time_shift).max(0) as u64;
                    }
                }
                // Clamp gap from user_message→thinking (model response delay)
                if let Some(user_t) = last_user_msg_t.take() {
                    let gap = orig_t.saturating_sub(user_t);
                    if gap > opts.response_delay_max_ms {
                        time_shift -= (gap - opts.response_delay_max_ms) as i64;
                        new_t = (orig_t as i64 + time_shift).max(0) as u64;
                    }
                }

                let clamped = (*duration).min(opts.think_max_ms);
                out.push(TimelineEvent {
                    t: new_t,
                    kind: TimelineEventKind::Thinking {
                        duration: clamped,
                        usage_unavailable: *usage_unavailable,
                    },
                });
                continue;
            }
            TimelineEventKind::UserMessage { .. } => {
                // Compress gap after last done
                if let Some(done_t) = last_done_t.take() {
                    let gap = orig_t.saturating_sub(done_t);
                    if gap > opts.gap_max_ms {
                        time_shift -= (gap - opts.gap_max_ms) as i64;
                        new_t = (orig_t as i64 + time_shift).max(0) as u64;
                    }
                }
                last_user_msg_t = Some(orig_t);
            }
            TimelineEventKind::ToolStart { .. } => {
                if tool_depth == 0 {
                    tool_span_start_t = Some(orig_t);
                }
                tool_depth += 1;
            }
            TimelineEventKind::ToolDone { .. } => {
                tool_depth = tool_depth.saturating_sub(1);
                if tool_depth == 0 {
                    if let Some(start_t) = tool_span_start_t.take() {
                        let span = orig_t.saturating_sub(start_t);
                        if span > opts.tool_max_ms {
                            time_shift -= (span - opts.tool_max_ms) as i64;
                            new_t = (orig_t as i64 + time_shift).max(0) as u64;
                        }
                    }
                    last_tool_done_t = Some(orig_t);
                }
            }
            TimelineEventKind::Done => {
                last_done_t = Some(orig_t);
            }
            _ => {}
        }

        out.push(TimelineEvent {
            t: new_t,
            kind: event.kind.clone(),
        });
    }

    out
}

/// Options for [`auto_edit_timeline`].
pub struct AutoEditOpts {
    /// Max ms for a tool_start→tool_done span (default: 800)
    pub tool_max_ms: u64,
    /// Max ms gap between done→next user_message (default: 2000)
    pub gap_max_ms: u64,
    /// Max ms for thinking duration (default: 1200)
    pub think_max_ms: u64,
    /// Max ms between user_message→thinking (model response delay, default: 1000)
    pub response_delay_max_ms: u64,
}

impl Default for AutoEditOpts {
    fn default() -> Self {
        Self {
            tool_max_ms: 800,
            gap_max_ms: 2000,
            think_max_ms: 1200,
            response_delay_max_ms: 1000,
        }
    }
}
