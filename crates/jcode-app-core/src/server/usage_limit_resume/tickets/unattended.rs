// Purpose: Remember which waits go on with no client, so that one looking in on the session does not end their retry.
// Invariants: A session counts as unattended while any lifecycle that waits for its end holds the mark.
use super::{PENDING, running_wait};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Sessions whose wait goes on with no client, counted per lifecycle that
/// waits for its end.
static UNATTENDED: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// While held, a client that looks in on the session and leaves again does not
/// end its retry.
pub(in crate::server) struct Unattended(String);

/// The session's last client leaves: its wait goes on without one. A retry that
/// is out already does only if it went out unattended.
pub(in crate::server) fn unattended(session_id: &str) -> Option<Unattended> {
    let parked = running_wait(session_id).is_some();
    let waits = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id);
    let already = UNATTENDED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id);
    (parked || (waits && already)).then(|| go_on_unattended(session_id))
}

pub(in crate::server) fn go_on_unattended(session_id: &str) -> Unattended {
    let mut unattended = UNATTENDED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *unattended.entry(session_id.to_string()).or_default() += 1;
    Unattended(session_id.to_string())
}

impl Drop for Unattended {
    fn drop(&mut self) {
        let mut unattended = UNATTENDED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(count) = unattended.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                unattended.remove(&self.0);
            }
        }
    }
}
