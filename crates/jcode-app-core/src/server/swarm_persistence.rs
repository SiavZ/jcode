// Purpose: Serialize plans and member records, guard snapshot writes and read standalone worker activity.
// Invariants: Order operations per swarm, preserve hook identities and remove orphan backups when dissolving a swarm.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/retention.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_hook_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/backups.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
// └── crates/jcode-app-core/src/server/swarm_tests.rs
use super::{SwarmMember, SwarmTaskProgress, VersionedPlan};
use crate::protocol::ServerEvent;
use crate::storage;
use jcode_swarm_core::{SwarmLifecycleStatus, SwarmMemberRecord};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Directory name under the durable state dir (`~/.jcode/state`).
const SWARM_STATE_DIR: &str = "swarm";
#[path = "swarm_persistence_member.rs"]
mod member_lifecycle;
pub(super) use member_lifecycle::persist_member_lifecycle;
/// Pre-0.36 location under the runtime dir (tmpfs on Linux, wiped on reboot).
const LEGACY_SWARM_STATE_DIR: &str = "jcode-swarm-state";

/// Serialize each swarm's complete snapshot/read/write operation. Callers must
/// acquire this before reading the independently locked in-memory maps so an
/// older snapshot cannot finish after a newer one.
static SWARM_OPERATION_LOCKS: LazyLock<StdMutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

/// Protect primary/backup comparisons and filesystem updates, including tests
/// and recovery paths that invoke the synchronous persistence helpers directly.
static SWARM_FILE_LOCKS: LazyLock<StdMutex<HashMap<String, Weak<StdMutex<()>>>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SwarmStateFileVersion(Option<Vec<u8>>);

pub(super) fn swarm_operation_lock(swarm_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = SWARM_OPERATION_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(swarm_id).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(swarm_id.to_string(), Arc::downgrade(&lock));
    lock
}

fn swarm_file_lock(swarm_id: &str) -> Arc<StdMutex<()>> {
    let mut locks = SWARM_FILE_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(swarm_id).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(StdMutex::new(()));
    locks.insert(swarm_id.to_string(), Arc::downgrade(&lock));
    lock
}

pub(super) struct LoadedSwarmRuntimeState {
    pub plans: HashMap<String, VersionedPlan>,
    pub coordinators: HashMap<String, String>,
    pub members: HashMap<String, SwarmMember>,
    pub swarms_by_id: HashMap<String, HashSet<String>>,
}

/// Recovery note on an idle headless worker that a server restart stopped.
/// No headless process survives a restart (issue #1651).
pub(super) const IDLE_WORKER_NOT_RESTORED_NOTE: &str =
    "idle worker not restored after server restart";
/// Suffix appended only after the owner's model-facing interrupt was accepted.
/// Persisting it suppresses reconnect/restart duplicates. Delivery precedes
/// acknowledgement, so a crash in between may repeat a notice rather than lose it.
pub(super) const OWNER_NOTIFIED_NOTE: &str = "owner notified";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedSwarmState {
    pub swarm_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PersistedVersionedPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<PersistedSwarmMember>,
    pub updated_at_unix_ms: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedVersionedPlan {
    pub items: Vec<crate::plan::PlanItem>,
    pub version: u64,
    pub participants: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub task_progress: HashMap<String, SwarmTaskProgress>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedSwarmMember {
    #[serde(flatten)]
    pub record: SwarmMemberRecord,
    /// Wall-clock time when the member entered its current terminal status.
    /// Legacy snapshots omit this; their snapshot timestamp becomes the
    /// conservative migration fallback so reports are not discarded eagerly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_since_unix_ms: Option<u64>,
    /// Hook identity of a spawned worker, so a daemon reload keeps enriching
    /// its hooks. The in-memory registry alone would lose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_identity: Option<crate::hooks::SwarmIdentity>,
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(not(test))]
fn state_dir() -> PathBuf {
    storage::durable_state_dir().join(SWARM_STATE_DIR)
}

/// Unit tests that exercise high-level swarm mutation helpers do not all set
/// `JCODE_RUNTIME_DIR`. Never let those tests fall through to the real
/// `~/.jcode/state/swarm`: that leaked synthetic `swarm-1` plans/members into
/// live user state during ordinary `cargo test` runs. Tests that need an
/// isolated explicit location still set `JCODE_RUNTIME_DIR` and use the normal
/// resolver; otherwise use a process-local temp directory.
#[cfg(test)]
fn state_dir() -> PathBuf {
    if jcode_env::var_os("JCODE_RUNTIME_DIR").is_some() {
        storage::durable_state_dir().join(SWARM_STATE_DIR)
    } else {
        std::env::temp_dir()
            .join(format!("jcode-test-state-{}", std::process::id()))
            .join(SWARM_STATE_DIR)
    }
}

fn legacy_state_dir() -> PathBuf {
    storage::runtime_dir().join(LEGACY_SWARM_STATE_DIR)
}

mod recovery;
pub(super) use recovery::{from_persisted_member, load_runtime_state};
#[cfg(test)]
use recovery::{persisted_plan_is_expired, recover_member_status};

pub(super) fn state_path(swarm_id: &str) -> PathBuf {
    let sanitized: String = swarm_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    state_dir().join(format!("{}.json", sanitized))
}

#[cfg(test)]
fn read_primary_version(swarm_id: &str) -> SwarmStateFileVersion {
    SwarmStateFileVersion(std::fs::read(state_path(swarm_id)).ok())
}

#[cfg(test)]
pub(super) fn capture_swarm_state_version(swarm_id: &str) -> SwarmStateFileVersion {
    let file_lock = swarm_file_lock(swarm_id);
    let _guard = file_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read_primary_version(swarm_id)
}

fn remove_snapshot_files(swarm_id: &str) -> bool {
    let path = state_path(swarm_id);
    // First atomically replace the primary with an empty tombstone. The write
    // may rotate the old primary to `.bak`, but load_runtime_state ignores that
    // backup while the tombstone exists. Thus every crash point is safe: before
    // rename the deletion did not happen, and after rename the old state is
    // already logically invalid even if physical cleanup is interrupted.
    let tombstone = PersistedSwarmState {
        swarm_id: swarm_id.to_string(),
        plan: None,
        coordinator_session_id: None,
        members: Vec::new(),
        updated_at_unix_ms: now_unix_ms(),
    };
    if let Err(err) = storage::write_json_fast(&path, &tombstone) {
        crate::logging::warn(&format!(
            "Failed to tombstone swarm state {}: {}",
            path.display(),
            err
        ));
        return false;
    }

    let mut removed = true;
    for candidate in [path.with_extension("bak"), path] {
        if let Err(err) = std::fs::remove_file(&candidate)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            removed = false;
            crate::logging::warn(&format!(
                "Failed to remove swarm state {}: {}",
                candidate.display(),
                err
            ));
        }
    }
    removed
}

pub(super) fn from_persisted_plan(
    mut plan: PersistedVersionedPlan,
    updated_at_unix_ms: u64,
) -> VersionedPlan {
    for item in &mut plan.items {
        if item.status == "running" {
            item.status = "running_stale".to_string();
            plan.task_progress
                .entry(item.id.clone())
                .or_default()
                .stale_since_unix_ms
                .get_or_insert(updated_at_unix_ms);
        }
    }
    let mut plan = VersionedPlan {
        items: plan.items,
        version: plan.version,
        participants: plan.participants.into_iter().collect(),
        task_progress: plan.task_progress,
    };
    plan.prune_side_maps();
    plan
}

fn to_persisted_plan(plan: &VersionedPlan) -> PersistedVersionedPlan {
    let mut participants: Vec<String> = plan.participants.iter().cloned().collect();
    participants.sort();
    PersistedVersionedPlan {
        items: plan.items.clone(),
        version: plan.version,
        participants,
        task_progress: plan.task_progress.clone(),
    }
}

fn to_persisted_member(member: &SwarmMember, snapshot_unix_ms: u64) -> PersistedSwarmMember {
    let terminal_since_unix_ms =
        super::swarm::member_status_is_terminal(&member.status).then(|| {
            snapshot_unix_ms.saturating_sub(member.last_status_change.elapsed().as_millis() as u64)
        });
    PersistedSwarmMember {
        record: member.durable_record(),
        terminal_since_unix_ms,
        hook_identity: crate::hooks::swarm_identity(&member.session_id),
    }
}

pub(super) fn transfer_snapshot(runtime: &super::state::SwarmRuntime) -> PersistedSwarmState {
    let updated_at_unix_ms = now_unix_ms();
    PersistedSwarmState {
        swarm_id: runtime.swarm_id.clone(),
        plan: runtime.plan.as_ref().map(to_persisted_plan),
        coordinator_session_id: runtime.coordinator_session_id.clone(),
        members: runtime
            .members
            .iter()
            .map(|member| to_persisted_member(member, updated_at_unix_ms))
            .collect(),
        updated_at_unix_ms,
    }
}

pub(super) fn write_transfer_snapshot(snapshot: &PersistedSwarmState) -> anyhow::Result<()> {
    let file_lock = swarm_file_lock(&snapshot.swarm_id);
    let _guard = file_lock.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(existing) = read_transfer_snapshot(&snapshot.swarm_id)? {
        anyhow::ensure!(
            existing.swarm_id == snapshot.swarm_id,
            "swarm persistence path collision"
        );
    }
    storage::write_json_fast(&state_path(&snapshot.swarm_id), snapshot)
}

pub(super) fn read_transfer_snapshot(
    swarm_id: &str,
) -> anyhow::Result<Option<PersistedSwarmState>> {
    let path = state_path(swarm_id);
    if !path.exists() {
        return Ok(None);
    }
    let snapshot: PersistedSwarmState = storage::read_json(&path)?;
    anyhow::ensure!(
        snapshot.swarm_id == swarm_id,
        "swarm persistence path collision for {swarm_id}"
    );
    Ok(Some(snapshot))
}

/// `jcode run` owns its loop outside the daemon. Read ownership from the
/// durable roster, but use live turn markers, not saved status, for activity.
/// Never start a daemon or register a swarm just to consider a reminder.
pub(crate) fn standalone_active_workers(session_id: &str) -> Option<usize> {
    if !crate::config::config().features.swarm {
        return None;
    }
    let id = super::util::swarm_id_for_session(session_id)?;
    let snapshot = match read_transfer_snapshot(&id) {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => return Some(0),
        Err(error) => {
            crate::logging::debug(&format!(
                "Skipping worker count: cannot read swarm roster: {error:#}"
            ));
            return None;
        }
    };
    let active = crate::session::streaming_session_ids();
    let mut count = 0;
    for member in snapshot.members {
        let worker = member.record;
        if worker.session_id == session_id && worker.report_back_to_session_id.is_some() {
            return None;
        }
        if worker.report_back_to_session_id.as_deref() == Some(session_id)
            && active.contains(&worker.session_id)
        {
            count += 1;
        }
    }
    Some(count)
}

pub(super) fn persist_swarm_state(
    swarm_id: &str,
    swarm_plan: Option<&VersionedPlan>,
    coordinator_session_id: Option<&str>,
    swarm_members: &[SwarmMember],
) {
    let file_lock = swarm_file_lock(swarm_id);
    let _guard = file_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if swarm_plan.is_none() && coordinator_session_id.is_none() && swarm_members.is_empty() {
        let _ = remove_snapshot_files(swarm_id);
        return;
    }

    // A snapshot can be captured before another task advances the plan and
    // reach disk afterwards. Never let that stale completion regress the
    // durable plan. Full member/coordinator ordering is provided by the
    // per-swarm operation lock around load_runtime + this write.
    if let Some(candidate_plan) = swarm_plan
        && let Ok(current) = storage::read_json::<PersistedSwarmState>(&state_path(swarm_id))
        && current
            .plan
            .as_ref()
            .is_some_and(|plan| plan.version > candidate_plan.version)
    {
        return;
    }

    let snapshot_unix_ms = now_unix_ms();
    let mut members = swarm_members
        .iter()
        .map(|member| to_persisted_member(member, snapshot_unix_ms))
        .collect::<Vec<_>>();
    members.sort_by(|left, right| left.record.session_id.cmp(&right.record.session_id));

    let state = PersistedSwarmState {
        swarm_id: swarm_id.to_string(),
        plan: swarm_plan.map(to_persisted_plan),
        coordinator_session_id: coordinator_session_id.map(str::to_string),
        members,
        updated_at_unix_ms: snapshot_unix_ms,
    };

    if let Err(err) = storage::write_json_fast(&state_path(swarm_id), &state) {
        crate::logging::warn(&format!(
            "Failed to persist swarm state {}: {}",
            swarm_id, err
        ));
    }
}

#[cfg(test)]
pub(super) fn remove_swarm_state(swarm_id: &str) {
    let file_lock = swarm_file_lock(swarm_id);
    let _guard = file_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = remove_snapshot_files(swarm_id);
}

#[cfg(test)]
pub(super) fn remove_swarm_state_if_version(
    swarm_id: &str,
    expected: &SwarmStateFileVersion,
) -> bool {
    let file_lock = swarm_file_lock(swarm_id);
    let _guard = file_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if &read_primary_version(swarm_id) != expected {
        return false;
    }
    remove_snapshot_files(swarm_id)
}

#[cfg(test)]
#[path = "swarm_persistence_status_tests.rs"]
mod status_tests;

#[cfg(test)]
#[path = "swarm_persistence_tests.rs"]
mod swarm_persistence_tests;
