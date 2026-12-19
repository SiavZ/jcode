// Purpose: Build session tool HTTP clients for one or more profiles inside the session environment.
// Invariants: Every requested profile is selected through the same session environment snapshot, and a single client is the first of that list.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_http/selection.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── external: anyhow [runtime]
// └── external: reqwest [runtime]
use super::{Profile, select};
use anyhow::Result;

pub(crate) fn client(session: &str, profile: Profile) -> Result<reqwest::Client> {
    clients(session, &[profile]).map(|mut clients| clients.remove(0))
}

pub(crate) fn clients(session: &str, profiles: &[Profile]) -> Result<Vec<reqwest::Client>> {
    crate::session_env::with_session_env(session, |env| {
        profiles
            .iter()
            .map(|&profile| select(env, profile))
            .collect()
    })
}
