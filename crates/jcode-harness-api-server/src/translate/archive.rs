// Purpose: Apply archive, restore and retention requests and archive owned attachments at disconnect.
// Invariants: Explicit archive changes require a stored session. Writes hold the state lock through atomic replacement.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// └── crates/jcode-harness-api-server/src/translate/session_list.rs

use super::*;

#[derive(Debug, Default)]
pub(super) struct ArchiveState {
    pub(super) sessions: BTreeMap<String, u64>,
    pub(super) archive_after_days: Option<u32>,
}

impl BridgeState {
    pub(super) fn archive_session_request(api_id: u64, request: &Value) -> Vec<Outbound> {
        let session_id = request["session_id"].as_str().unwrap_or("");
        if Self::session_record_path(session_id).is_none_or(|path| !path.is_file()) {
            return Self::error_reply(api_id, ErrorCode::UnknownSession, "session does not exist");
        }
        let _write_guard = Self::state_write_guard();
        let mut archive = Self::load_archive_state();
        archive
            .sessions
            .insert(session_id.to_string(), Self::now_ms());
        match Self::save_archive_state(&archive) {
            Ok(()) => vec![Outbound::Reply(ServerFrame::reply(api_id, ApiEvent::Ok))],
            Err(message) => Self::error_reply(api_id, ErrorCode::Internal, &message),
        }
    }

    pub(super) fn restore_session_request(api_id: u64, request: &Value) -> Vec<Outbound> {
        let session_id = request["session_id"].as_str().unwrap_or("");
        if Self::session_record_path(session_id).is_none_or(|path| !path.is_file()) {
            return Self::error_reply(api_id, ErrorCode::UnknownSession, "session does not exist");
        }
        let _write_guard = Self::state_write_guard();
        let mut archive = Self::load_archive_state();
        archive.sessions.remove(session_id);
        match Self::save_archive_state(&archive) {
            Ok(()) => vec![Outbound::Reply(ServerFrame::reply(api_id, ApiEvent::Ok))],
            Err(message) => Self::error_reply(api_id, ErrorCode::Internal, &message),
        }
    }

    pub(super) fn set_retention_policy_request(api_id: u64, request: &Value) -> Vec<Outbound> {
        let days = match request.get("archive_after_days") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_u64() {
                Some(days @ 1..=36_500) => Some(days as u32),
                _ => {
                    return Self::error_reply(
                        api_id,
                        ErrorCode::InvalidRequest,
                        "archive_after_days must be 1..=36500, or null to disable",
                    );
                }
            },
        };
        let _write_guard = Self::state_write_guard();
        let mut archive = Self::load_archive_state();
        archive.archive_after_days = days;
        match Self::save_archive_state(&archive) {
            Ok(()) => vec![Outbound::Reply(ServerFrame::reply(api_id, ApiEvent::Ok))],
            Err(message) => Self::error_reply(api_id, ErrorCode::Internal, &message),
        }
    }

    pub(crate) fn archive_owned_session(session: &str) -> Result<(), String> {
        // A new session may not have a transcript yet. The confirmed daemon ID
        // is sufficient for this reversible archive marker.
        let _guard = Self::state_write_guard();
        let mut archive = Self::load_archive_state();
        archive.sessions.insert(session.to_owned(), Self::now_ms());
        Self::save_archive_state(&archive)
    }

    fn archive_state_path() -> Option<std::path::PathBuf> {
        Some(Self::jcode_home()?.join("sdk-archive.json"))
    }

    pub(super) fn load_archive_state() -> ArchiveState {
        let Some(path) = Self::archive_state_path() else {
            return ArchiveState::default();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return ArchiveState::default();
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return ArchiveState::default();
        };
        let sessions = value["sessions"]
            .as_object()
            .map_or_else(BTreeMap::new, |sessions| {
                sessions
                    .iter()
                    .filter_map(|(id, at)| at.as_u64().map(|at| (id.clone(), at)))
                    .collect()
            });
        ArchiveState {
            sessions,
            archive_after_days: value["archive_after_days"].as_u64().map(|days| days as u32),
        }
    }

    pub(super) fn save_archive_state(state: &ArchiveState) -> Result<(), String> {
        let path =
            Self::archive_state_path().ok_or_else(|| "could not resolve jcode home".to_string())?;
        let parent = path
            .parent()
            .ok_or_else(|| "invalid archive path".to_string())?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let value = json!({
            "sessions": state.sessions,
            "archive_after_days": state.archive_after_days,
        });
        Self::atomic_owner_write(
            &path,
            serde_json::to_string_pretty(&value)
                .map_err(|error| error.to_string())?
                .as_bytes(),
        )
    }
}
