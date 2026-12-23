// Purpose: Migrate legacy snapshots, restore plans and members, and hydrate live todo projections.
// Invariants: Prefer primaries and the newest member assignment. Prune expired records and never revive a detached process as ready.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/retention.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: tempfile [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_hook_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/backups.rs
// └── crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
use super::*;

/// Dormant plans are durable for recovery, but not immortal. A plan with no
/// active/assigned work that has not had *any* swarm snapshot activity for a
/// week is stale coordination state and is removed during startup loading.
const DEFAULT_DORMANT_PLAN_RETENTION_SECS: u64 = 7 * 24 * 60 * 60;

fn dormant_plan_retention() -> Duration {
    Duration::from_secs(
        jcode_env::var("JCODE_SWARM_DORMANT_PLAN_RETENTION_SECS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_DORMANT_PLAN_RETENTION_SECS),
    )
}

fn persisted_plan_is_dormant(plan: &PersistedVersionedPlan) -> bool {
    plan.items.is_empty()
        || plan
            .items
            .iter()
            .all(|item| item.assigned_to.is_none() && !jcode_plan::is_active_status(&item.status))
}

pub(super) fn persisted_plan_is_expired(
    plan: &PersistedVersionedPlan,
    snapshot_updated_at_unix_ms: u64,
    loaded_at_unix_ms: u64,
    retention: Duration,
) -> bool {
    if plan.items.is_empty() {
        return true;
    }
    persisted_plan_is_dormant(plan)
        && loaded_at_unix_ms.saturating_sub(snapshot_updated_at_unix_ms)
            >= retention.as_millis() as u64
}

// A durable directory can legitimately become empty after the last dissolution.
fn migrate_legacy_state() -> anyhow::Result<()> {
    let dir = state_dir();
    let marker = dir.join(".legacy-migrated");
    if marker.try_exists()? {
        return Ok(());
    }
    let pending = dir.join(".legacy-import");
    if !pending.try_exists()? {
        let legacy = legacy_state_dir();
        if !legacy.try_exists()? {
            return Ok(());
        }
        storage::ensure_dir(&dir)?;
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("json" | "bak")
            ) && path.is_file()
            {
                // An earlier release already migrated this directory.
                return storage::write_bytes(&marker, b"");
            }
        }

        // Stage the entire import before publishing any primary. After a
        // crash, only files still in this directory need to be installed.
        let staged = tempfile::tempdir_in(&dir)?;
        for entry in std::fs::read_dir(legacy)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "json") && entry.file_type()?.is_file() {
                storage::write_bytes(
                    &staged.path().join(entry.file_name()),
                    &std::fs::read(path)?,
                )?;
            }
        }
        std::fs::rename(staged.path(), &pending)?;
    }
    for entry in std::fs::read_dir(&pending)? {
        let entry = entry?;
        let target = dir.join(entry.file_name());
        if target.try_exists()? || target.with_extension("bak").try_exists()? {
            // A newer durable snapshot supersedes this staged copy.
            std::fs::remove_file(entry.path())?;
        } else {
            std::fs::rename(entry.path(), target)?;
        }
    }
    storage::write_bytes(&marker, b"")?;
    std::fs::remove_dir(&pending)?;
    Ok(())
}

fn append_recovery_detail(detail: Option<String>, note: &str) -> Option<String> {
    match detail {
        Some(existing) if !existing.trim().is_empty() => Some(format!("{} ({})", existing, note)),
        _ => Some(note.to_string()),
    }
}

pub(super) fn recover_member_status(
    status: SwarmLifecycleStatus,
    detail: Option<String>,
    is_headless: bool,
) -> (SwarmLifecycleStatus, Option<String>) {
    if matches!(&status, SwarmLifecycleStatus::Other(value) if matches!(value.as_str(), "suspended" | "paused"))
    {
        return (status, detail);
    }
    if status == SwarmLifecycleStatus::Running {
        return (
            SwarmLifecycleStatus::Crashed,
            append_recovery_detail(detail, "recovered after reload while running"),
        );
    }

    // No client or headless process survives a server restart. A connected TUI
    // will explicitly mark its member ready again during subscribe; until that
    // happens, restoring a persisted `ready` member as live creates a ghost
    // that can never enter terminal-member GC. This previously resurrected
    // hundreds of detached historical clients as ready on every reload.
    if status == SwarmLifecycleStatus::Ready {
        return (
            SwarmLifecycleStatus::Stopped,
            append_recovery_detail(
                detail,
                if is_headless {
                    IDLE_WORKER_NOT_RESTORED_NOTE
                } else {
                    "client not attached after server restart"
                },
            ),
        );
    }

    // Done headless members finished their work before the reload. Nothing
    // in-flight was lost and their completion report remains available.
    if is_headless
        && !matches!(
            status,
            SwarmLifecycleStatus::Completed
                | SwarmLifecycleStatus::Done
                | SwarmLifecycleStatus::Failed
                | SwarmLifecycleStatus::Stopped
        )
    {
        return (
            SwarmLifecycleStatus::Crashed,
            append_recovery_detail(detail, "headless session did not survive reload"),
        );
    }

    (status, detail)
}

fn recovered_member_event_tx() -> mpsc::UnboundedSender<ServerEvent> {
    let (tx, rx) = mpsc::unbounded_channel();
    drop(rx);
    tx
}

pub(in crate::server) fn from_persisted_member(
    member: PersistedSwarmMember,
    snapshot_updated_at_unix_ms: u64,
    loaded_at_unix_ms: u64,
    terminal_retention: Duration,
) -> Option<SwarmMember> {
    let record = member.record;
    let original_status = record.status.as_str();
    let was_terminal_before_recovery =
        super::super::swarm::member_status_is_terminal(original_status.as_ref());
    let (status, detail) = recover_member_status(record.status, record.detail, record.is_headless);
    let status_text = status.as_str();
    let terminal_since_unix_ms =
        super::super::swarm::member_status_is_terminal(status_text.as_ref()).then(|| {
            member
                .terminal_since_unix_ms
                .unwrap_or(if was_terminal_before_recovery {
                    snapshot_updated_at_unix_ms
                } else {
                    loaded_at_unix_ms
                })
        });
    if terminal_since_unix_ms.is_some_and(|terminal_since| {
        loaded_at_unix_ms.saturating_sub(terminal_since) >= terminal_retention.as_millis() as u64
    }) {
        return None;
    }

    let mut recovered = SwarmMember::from_record(
        SwarmMemberRecord {
            status,
            detail,
            ..record
        },
        recovered_member_event_tx(),
    );
    if let Some(terminal_since) = terminal_since_unix_ms {
        let terminal_age = Duration::from_millis(loaded_at_unix_ms.saturating_sub(terminal_since));
        recovered.last_status_change = Instant::now()
            .checked_sub(terminal_age)
            .unwrap_or_else(Instant::now);
    }
    hydrate_member_todos(&mut recovered);
    Some(recovered)
}

/// Todo snapshots live only in memory on the swarm member, so a reload would
/// otherwise blank every worker's todo list until its next `todo` call. The
/// session's todo file is the source of truth, so rebuild the snapshot from it.
fn hydrate_member_todos(member: &mut SwarmMember) {
    let Ok(todos) = crate::todo::load_todos(&member.session_id) else {
        return;
    };
    if todos.is_empty() {
        return;
    }
    let completed = todos.iter().filter(|t| t.status == "completed").count() as u32;
    member.todo_progress = Some((completed, todos.len() as u32));
    member.todo_items = super::super::background_tasks::compact_todo_items(&todos);
    let (statuses, blocked_reason) =
        super::super::background_tasks::todo_runtime_projection(&todos);
    member.runtime.todo_statuses = statuses;
    member.runtime.todo_blocked_reason = blocked_reason;
}

pub(in crate::server) fn load_runtime_state() -> LoadedSwarmRuntimeState {
    if let Err(error) = migrate_legacy_state() {
        crate::logging::warn(&format!("Failed to migrate legacy swarm state: {error:#}"));
    }
    let dir = state_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return LoadedSwarmRuntimeState {
            plans: HashMap::new(),
            coordinators: HashMap::new(),
            members: HashMap::new(),
            swarms_by_id: HashMap::new(),
        };
    };

    let mut plans = HashMap::new();
    let mut coordinators = HashMap::new();
    let mut members = HashMap::new();
    let mut swarms_by_id: HashMap<String, HashSet<String>> = HashMap::new();
    let loaded_at_unix_ms = now_unix_ms();
    let terminal_retention = super::super::swarm::swarm_terminal_member_retention();
    let plan_retention = dormant_plan_retention();
    let mut pruned_terminal_members = 0usize;
    let mut pruned_dormant_plans = 0usize;
    let mut pruned_members_by_swarm: HashMap<String, HashSet<String>> = HashMap::new();
    let mut pruned_plan_swarms: HashSet<String> = HashSet::new();
    // Issue #1650: a session may appear in several snapshots when an older
    // build moved it between swarms without rewriting the previous snapshot
    // (a resumed session kept its temporary `session:<temp>` swarm id). Only
    // the newest record is the member's real swarm. Track which snapshot
    // provided each member so stale duplicates do not attribute it to
    // swarms it no longer belongs to.
    let mut member_source: HashMap<String, (u64, String)> = HashMap::new();
    let mut superseded_member_swarms: HashSet<String> = HashSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        // A primary wins even if corrupt: read_json performs backup recovery.
        // Never publish an uncommitted .tmp.<pid>.<nonce> snapshot.
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("json") => {}
            Some("bak") if !path.with_extension("json").exists() => {}
            _ => continue,
        }
        let Ok(state) = storage::read_json::<PersistedSwarmState>(&path) else {
            continue;
        };
        let swarm_id = state.swarm_id.clone();
        if let Some(plan) = state.plan {
            if persisted_plan_is_expired(
                &plan,
                state.updated_at_unix_ms,
                loaded_at_unix_ms,
                plan_retention,
            ) {
                pruned_dormant_plans += 1;
                pruned_plan_swarms.insert(swarm_id.clone());
            } else {
                plans.insert(
                    swarm_id.clone(),
                    from_persisted_plan(plan, state.updated_at_unix_ms),
                );
            }
        }
        if let Some(coordinator_session_id) = state.coordinator_session_id {
            coordinators.insert(swarm_id, coordinator_session_id);
        }
        for member in state.members {
            let Some(member_swarm_id) = member.record.swarm_id.clone() else {
                continue;
            };
            let member_session_id = member.record.session_id.clone();
            if let Some((existing_updated_at, existing_swarm_id)) =
                member_source.get(&member_session_id).cloned()
            {
                if existing_updated_at >= state.updated_at_unix_ms {
                    superseded_member_swarms.insert(member_swarm_id.clone());
                    continue;
                }
                if let Some(session_ids) = swarms_by_id.get_mut(&existing_swarm_id) {
                    session_ids.remove(&member_session_id);
                    if session_ids.is_empty() {
                        swarms_by_id.remove(&existing_swarm_id);
                    }
                }
                members.remove(&member_session_id);
                superseded_member_swarms.insert(existing_swarm_id);
            }
            member_source.insert(
                member_session_id.clone(),
                (state.updated_at_unix_ms, member_swarm_id.clone()),
            );
            let hook_identity = member.hook_identity.clone();
            let Some(member) = from_persisted_member(
                member,
                state.updated_at_unix_ms,
                loaded_at_unix_ms,
                terminal_retention,
            ) else {
                pruned_terminal_members += 1;
                pruned_members_by_swarm
                    .entry(member_swarm_id)
                    .or_default()
                    .insert(member_session_id);
                continue;
            };
            swarms_by_id
                .entry(member_swarm_id.clone())
                .or_default()
                .insert(member_session_id.clone());
            // Restore the worker's hook identity without firing any event, so
            // a resumed worker keeps its swarm fields and a later end hook.
            if let Some(identity) = hook_identity {
                crate::hooks::register_swarm_identity(&member_session_id, identity);
            }
            members.insert(member_session_id, member);
        }
    }
    coordinators.retain(|swarm_id, session_id| {
        !pruned_members_by_swarm
            .get(swarm_id)
            .is_some_and(|pruned| pruned.contains(session_id))
    });
    for (swarm_id, pruned_session_ids) in &pruned_members_by_swarm {
        if let Some(plan) = plans.get_mut(swarm_id) {
            plan.participants
                .retain(|session_id| !pruned_session_ids.contains(session_id));
        }
    }
    // Rewrite every affected snapshot once so startup collection shrinks the
    // durable state too. Without this, the same expired records would be parsed
    // and discarded on every restart forever.
    let rewritten_swarms: HashSet<String> = pruned_members_by_swarm
        .keys()
        .chain(pruned_plan_swarms.iter())
        .chain(superseded_member_swarms.iter())
        .cloned()
        .collect();
    for swarm_id in &rewritten_swarms {
        let retained_members = swarms_by_id
            .get(swarm_id)
            .into_iter()
            .flat_map(|session_ids| session_ids.iter())
            .filter_map(|session_id| members.get(session_id).cloned())
            .collect::<Vec<_>>();
        persist_swarm_state(
            swarm_id,
            plans.get(swarm_id),
            coordinators.get(swarm_id).map(String::as_str),
            &retained_members,
        );
    }
    if pruned_terminal_members > 0 {
        crate::logging::info(&format!(
            "Pruned {pruned_terminal_members} expired terminal swarm member(s) while loading durable state"
        ));
    }
    if pruned_dormant_plans > 0 {
        crate::logging::info(&format!(
            "Pruned {pruned_dormant_plans} expired dormant swarm plan(s) while loading durable state"
        ));
    }
    LoadedSwarmRuntimeState {
        plans,
        coordinators,
        members,
        swarms_by_id,
    }
}
