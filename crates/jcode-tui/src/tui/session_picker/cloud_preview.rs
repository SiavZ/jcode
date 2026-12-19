// Purpose: Read a leased transcript from a scoped cache or bounded SSH projection and hydrate it in a temporary directory.
// Invariants: Check target and returned identity, serve stale data during refresh and keep remote telemetry separate from local state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/projection_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/remote.py
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/timing.rs
// ├── external: python3 [runtime]
// ├── external: serde_json [runtime]
// ├── external: tempfile [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/projection_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_load.rs
//! Bounded, read-only cloud transcript reads. Never runs on the render thread.
use super::*;

mod cache;
mod timing;
#[cfg(test)]
use timing::STAGE_TIMINGS;
pub(super) use timing::StageTimer;
use timing::stage_result;
#[cfg(test)]
#[path = "cloud_preview/projection_tests.rs"]
mod projection_tests;

type CloudSnapshot = (Session, Option<crate::session_telemetry::SessionTelemetry>);

pub(in crate::tui::session_picker) const REMOTE_PROJECTOR: &str =
    include_str!("cloud_preview/remote.py");

pub(in crate::tui::session_picker) fn projection_script(mode: &str) -> String {
    format!("python3 - {mode} \"$1\" <<'JCODE_REMOTE_PY'\n{REMOTE_PROJECTOR}\nJCODE_REMOTE_PY\n")
}

pub(super) fn load(session_id: &str, host: &str) -> Option<CloudSnapshot> {
    let mut timer = StageTimer::new("load");
    if session_id.is_empty()
        || !session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || host.is_empty()
        || host.starts_with('-')
    {
        timer.outcome("skipped_invalid_target");
        return None;
    }
    let epoch = crate::storage::read_session_lease(session_id)
        .filter(|lease| lease.away_host.as_deref() == Some(host))
        .map_or(0, |lease| lease.epoch);
    let path = cache::path(session_id, host, epoch);
    let id = session_id.to_owned();
    let host = host.to_owned();
    let result = load_cached_or_fetch(session_id, path, move || fetch_bytes(&id, &host));
    if result.is_some() {
        timer.outcome("success");
    }
    result
}

/// A cloud cache is a preview replica, never a canonical local session. Even a
/// stale replica can be displayed offline while a single background reader
/// refreshes it. No SSH or workspace probe delays a cache hit.
fn load_cached_or_fetch(
    session_id: &str,
    path: Option<std::path::PathBuf>,
    fetch: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
) -> Option<CloudSnapshot> {
    let mut timer = StageTimer::new("cache_lookup");
    if let Some(path) = path.as_deref()
        && let Some(bytes) = cache::read(path)
        && let Some(snapshot) = parse_for_session(&bytes, session_id)
    {
        timer.outcome("hit");
        let mut refresh_timer = StageTimer::new("refresh_schedule");
        refresh_timer.outcome("skipped_fresh_or_in_flight");
        if !cache::fresh(path)
            && let Some(guard) = cache::begin_refresh(path)
        {
            let path = path.to_owned();
            let id = session_id.to_owned();
            let refresh = std::thread::Builder::new()
                .name("jcode-cloud-preview-refresh".into())
                .spawn(move || {
                    let _guard = guard;
                    fetch_and_cache(&id, Some(&path), fetch);
                });
            refresh_timer.outcome(if refresh.is_ok() { "success" } else { "error" });
        }
        return Some(snapshot);
    }
    timer.outcome("miss");
    drop(timer);
    fetch_and_cache(session_id, path.as_deref(), fetch)
}

fn fetch_and_cache(
    session_id: &str,
    path: Option<&std::path::Path>,
    fetch: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<CloudSnapshot> {
    let mut timer = StageTimer::new("refresh");
    let mut network = StageTimer::new("fetch");
    let bytes = fetch()?;
    network.outcome("success");
    drop(network);
    // Validate the full snapshot + journal before replacing the last good copy.
    let snapshot = parse_for_session(&bytes, session_id)?;
    if let Some(path) = path {
        if cache::write(path, &bytes).is_err() {
            timer.outcome("success_cache_unavailable");
            return Some(snapshot);
        }
    } else {
        let mut skipped = StageTimer::new("cache_write");
        skipped.outcome("skipped_unavailable");
    }
    timer.outcome("success");
    Some(snapshot)
}

fn parse_for_session(bytes: &[u8], session_id: &str) -> Option<CloudSnapshot> {
    let mut timer = StageTimer::new("parse");
    let snapshot = parse_preview(bytes)?;
    if snapshot.0.id != session_id {
        timer.outcome("identity_mismatch");
        return None;
    }
    timer.outcome("success");
    Some(snapshot)
}

fn fetch_bytes(session_id: &str, host: &str) -> Option<Vec<u8>> {
    let mut timer = StageTimer::new("ssh");
    let config = stage_result(crate::storage::jcode_dir, "ssh_config")?.join("cloud/ssh_config");
    let command = crate::tui::cloud_git::compressed_script_command(
        Some(host),
        config.is_file().then_some(config.as_path()),
        session_id,
        &projection_script("preview"),
    );
    let runtime = stage_result(
        || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
        },
        "ssh_runtime",
    )?;
    let (status, bytes) = runtime.block_on(crate::tui::cloud_git::bounded_output_for(
        command,
        Duration::from_secs(15),
        cache::MAX_BYTES,
        crate::tui::cloud_git::WorkspaceOperation::Preview,
    ))?;
    if !status.success() {
        timer.outcome("exit_failure");
        return None;
    }
    timer.outcome("success");
    Some(bytes)
}

fn parse_preview(
    bytes: &[u8],
) -> Option<(Session, Option<crate::session_telemetry::SessionTelemetry>)> {
    let first = bytes.iter().position(|b| *b == 0)?;
    // Old hosts and missing/malformed optional telemetry still yield a usable
    // transcript. Neither case is permission to consult the local sidecar.
    let second = bytes[first + 1..]
        .iter()
        .position(|b| *b == 0)
        .map(|offset| first + 1 + offset);
    let session = parse_transcript(&bytes[..second.unwrap_or(bytes.len())])?;
    let telemetry = second.and_then(|split| {
        let mut timer = StageTimer::new("telemetry_parse");
        let bytes = &bytes[split + 1..];
        if bytes.is_empty() {
            timer.outcome("skipped_absent");
            None
        } else {
            let result = stage_result(|| serde_json::from_slice(bytes), "telemetry_decode");
            if result.is_some() {
                timer.outcome("success");
            }
            result
        }
    });
    Some((session, telemetry))
}

fn parse_transcript(bytes: &[u8]) -> Option<Session> {
    let split = bytes.iter().position(|b| *b == 0)?;
    let dir = stage_result(tempfile::tempdir, "parse_tempdir")?;
    let path = dir.path().join("preview.json");
    stage_result(
        || std::fs::write(&path, &bytes[..split]),
        "parse_snapshot_write",
    )?;
    stage_result(
        || {
            std::fs::write(
                crate::session::session_journal_path_from_snapshot(&path),
                &bytes[split + 1..],
            )
        },
        "parse_journal_write",
    )?;
    stage_result(|| Session::load_from_path(&path), "parse_hydrate")
}

#[cfg(test)]
mod tests;
