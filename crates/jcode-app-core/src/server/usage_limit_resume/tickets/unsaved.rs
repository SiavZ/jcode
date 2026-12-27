// Purpose: Keep a provider wait in memory while the disk takes no record of it, and save it once the disk does.
// Invariants: Only a failed read or write keeps a wait here, never a damaged record. The lock of the pending resumes is taken first.
use super::{PENDING, ResumeState, ResumeTicket, durable};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

const FIRST_RETRY: Duration = Duration::from_secs(2);
const LONGEST_RETRY: Duration = Duration::from_secs(300);

/// The waits this daemon runs without their record, each with the generation
/// that its next save expects on disk.
type Unsaved = HashMap<String, (ResumeState, Option<String>)>;
static UNSAVED: LazyLock<Mutex<Unsaved>> = LazyLock::new(Default::default);

fn unsaved() -> MutexGuard<'static, Unsaved> {
    UNSAVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn state(session_id: &str) -> Option<ResumeState> {
    unsaved().get(session_id).map(|(state, _)| state.clone())
}

/// Whether the session's wait would be lost with its runner.
pub(in crate::server) fn only_in_memory(session_id: &str) -> bool {
    unsaved().contains_key(session_id)
}

/// Save a new wait, or keep it here when the disk fails. False when a newer
/// turn owns the record.
pub(super) fn save_or_keep(state: &ResumeState, expected: Option<&str>) -> anyhow::Result<bool> {
    let saved = durable::save(state, expected);
    unsaved().remove(&state.session_id);
    match saved {
        Err(error) if error.is::<std::io::Error>() => {
            crate::logging::warn(&format!(
                "The provider wait of {} is only in memory: {error:#}",
                state.session_id
            ));
            let kept = (state.clone(), expected.map(str::to_string));
            unsaved().insert(state.session_id.clone(), kept);
            Ok(true)
        }
        saved => saved,
    }
}

/// The wait ended here. `keep`: the next attach takes it up, so try the disk
/// one last time.
pub(super) fn end(session_id: &str, keep: bool) {
    let ended = unsaved().remove(session_id);
    if keep
        && let Some((state, expected)) = ended
        && let Err(error) = durable::save(&state, expected.as_deref())
    {
        crate::logging::error(&format!(
            "The provider wait of {session_id} is lost: {error:#}"
        ));
    }
}

impl ResumeTicket {
    /// What the clients are told of this wait.
    pub(in crate::server::usage_limit_resume) fn told(&self, error: &anyhow::Error) -> String {
        let mut told = crate::util::format_error_chain(error);
        if state(&self.session_id).is_some() {
            told.push_str("\n\nJcode could not save this wait. It continues here, but a restart before the disk works again would end it.");
        }
        told
    }

    fn save(&self, state: &ResumeState) -> anyhow::Result<bool> {
        // A cancellation clears memory and disk under this lock.
        let _pending = PENDING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.token.is_cancelled() {
            return Ok(false);
        }
        let kept = unsaved().get(&self.session_id).cloned();
        let expected = match &kept {
            Some((_, expected)) => expected.as_deref(),
            None => Some(state.generation.as_str()),
        };
        let saved = durable::save(state, expected)?;
        unsaved().remove(&self.session_id);
        Ok(saved)
    }

    /// Resolves once the disk holds this wait. False when it was replaced.
    pub(super) async fn saved(&self, state: &ResumeState) -> bool {
        let mut pause = FIRST_RETRY;
        loop {
            match self.save(state) {
                Ok(saved) => return saved,
                Err(error) if error.is::<std::io::Error>() => crate::logging::warn(&format!(
                    "The disk still takes no provider wait of {}: {error:#}",
                    self.session_id
                )),
                // A damaged record: the retry reports it.
                Err(_) => return true,
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_RETRY);
        }
    }

    /// Save a wait that is only in memory as soon as the disk takes it.
    pub(super) async fn save_late(&self) {
        if let Some(state) = state(&self.session_id) {
            tokio::time::sleep(FIRST_RETRY).await;
            self.saved(&state).await;
        }
    }
}
