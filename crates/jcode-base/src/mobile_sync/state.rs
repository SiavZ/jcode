// Purpose: Read and cache sync state and merge progress under a cross-process file lock.
// Invariants: Reuse only identical bytes at the same path. Preserve opt-outs and reject commits across generation changes.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync_progress.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_progress_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// └── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
use super::*;

pub(super) fn state_lock() -> Result<std::fs::File> {
    let dir = storage::jcode_dir()?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mobile_sync.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

pub(super) fn state_path() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("mobile_sync.json"))
}

pub fn load_state() -> MobileSyncState {
    (*load_state_snapshot()).clone()
}

// One path and at most 1 MiB of source text are retained, never metadata-only
// authorization. Every caller reads the current file before comparing bytes.
pub(super) const MAX_CACHED_STATE_BYTES: usize = 1024 * 1024;
pub(super) struct ParsedState {
    pub(super) path: PathBuf,
    contents: String,
    state: Arc<MobileSyncState>,
}

pub(super) static PARSED_STATE: Mutex<Option<ParsedState>> = Mutex::new(None);

pub(super) fn load_state_snapshot() -> Arc<MobileSyncState> {
    let state = (|| -> Result<Arc<MobileSyncState>> {
        let path = state_path()?;
        if !path.exists() {
            return Ok(Arc::new(MobileSyncState::default()));
        }
        let contents = std::fs::read_to_string(&path)?;
        {
            let cached = PARSED_STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = cached.as_ref()
                && cached.path == path
                && cached.contents == contents
            {
                return Ok(Arc::clone(&cached.state));
            }
        }
        // Invalid schemas must take the original recovery/logging path. Do not
        // cache failures or a recovered backup under the invalid primary bytes.
        let parsed = match serde_json::from_str::<MobileSyncState>(&contents) {
            Ok(parsed) => Arc::new(parsed),
            Err(_) => return storage::read_json(&path).map(Arc::new),
        };
        let mut cached = PARSED_STATE.lock().unwrap_or_else(|e| e.into_inner());
        *cached = (contents.len() <= MAX_CACHED_STATE_BYTES).then(|| ParsedState {
            path,
            contents,
            state: Arc::clone(&parsed),
        });
        Ok(parsed)
    })();
    match state {
        Ok(state) => state,
        Err(error) => {
            crate::logging::warn(&format!("Could not load mobile sync state: {error:#}"));
            Arc::new(MobileSyncState::default())
        }
    }
}

pub fn save_state(state: &MobileSyncState) -> Result<()> {
    let _lock = state_lock()?;
    // Opt-in/out is authoritative, but an enable based on a stale read must
    // not discard progress committed by another daemon in the meantime.
    let mut next = load_state();
    if next.enabled != state.enabled {
        next.generation = next.generation.wrapping_add(1);
    }
    next.enabled = state.enabled;
    next.opted_out = state.opted_out && !state.enabled;
    if state.enabled {
        if next.generation == state.generation && next.destination == state.destination {
            merge_progress(&mut next, &state.sessions);
        }
    } else {
        next.destination = None;
        next.sessions.clear();
    }
    storage::write_json_secret(&state_path()?, &next)
}

/// Allow or refuse messages from the phone to sessions running here.
/// `save_state` never changes this, so a sync pass working from an older read
/// cannot undo the user's choice.
pub fn set_phone_messages_off(off: bool) -> Result<MobileSyncState> {
    let _lock = state_lock()?;
    let mut next = load_state();
    next.phone_messages_off = off;
    storage::write_json_secret(&state_path()?, &next)?;
    Ok(next)
}

pub(super) fn merge_progress(
    state: &mut MobileSyncState,
    updates: &BTreeMap<String, SessionProgress>,
) -> bool {
    let mut changed = false;
    for (id, progress) in updates {
        if progress::replaces(state.sessions.get(id), progress) {
            state.sessions.insert(id.clone(), progress.clone());
            changed = true;
        }
    }
    changed
}

pub(super) fn commit_progress(
    generation: u64,
    updates: &BTreeMap<String, SessionProgress>,
) -> Result<()> {
    if updates.is_empty() {
        return Ok(());
    }
    let _lock = state_lock()?;
    let current = load_state_snapshot();
    if let Some(commit) = progress::ProgressCommit::new(&current, generation, updates) {
        storage::write_json_secret(&state_path()?, &commit)?;
    }
    Ok(())
}

pub fn is_enabled() -> bool {
    load_state_snapshot().enabled
}

pub(super) fn sync_still_enabled(generation: u64) -> bool {
    let state = load_state_snapshot();
    state.enabled && state.generation == generation
}
