// Purpose: Persist usage reports atomically and replay published files on a serialized background worker.
// Invariants: Remove acknowledged events only after delivery, retain expired reports and clear pending files on opt-out.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/private_file.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox/tests.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// └── crates/jcode-telemetry-core/src/usage_outbox/tests.rs
//! Durable, at-least-once delivery for spend events. The server must deduplicate
//! `(id, event_id)`: a lost HTTP acknowledgement can always cause a replay.
//! No age or capacity eviction is performed. Events rejected beyond the server's
//! replay horizon remain on disk for inspection, not silently counted or dropped.
//! Opt-out deliberately deletes pending reports. A crash before publication,
//! unavailable/full storage, or an unreported provider usage frame can still lose
//! usage. Staging files from interrupted publication are never treated as events.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
#[cfg(not(test))]
use std::path::PathBuf;

const REPLAY_HORIZON_SECONDS: i64 = 7 * 24 * 60 * 60;

fn expired(payload: &Value, now: DateTime<Utc>) -> bool {
    payload["occurred_at"]
        .as_str()
        .and_then(|timestamp| DateTime::parse_from_rfc3339(timestamp).ok())
        .is_some_and(|timestamp| {
            now.signed_duration_since(timestamp) > chrono::Duration::seconds(REPLAY_HORIZON_SECONDS)
        })
}

fn warn_expired() {
    static LAST_WARNING: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST_WARNING
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if last.is_none_or(|time| time.elapsed() >= Duration::from_secs(3600)) {
        logging::warn(
            "expired usage telemetry retained on disk but skipped beyond the 7-day replay horizon",
        );
        *last = Some(Instant::now());
    }
}

#[cfg(not(test))]
fn directory() -> io::Result<PathBuf> {
    storage::jcode_dir()
        .map(|dir| dir.join("telemetry_usage_outbox"))
        .map_err(io::Error::other)
}

fn persist(dir: &Path, payload: &Value) -> io::Result<()> {
    let event_id = payload["event_id"]
        .as_str()
        .and_then(|value| uuid::Uuid::parse_str(value).ok())
        .ok_or_else(|| io::Error::other("usage report requires a UUID event_id"))?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{event_id}.json"));
    // A unique staging file avoids cross-process writers sharing a temporary
    // inode. Only fully synced files become visible to the delivery worker.
    let temporary = dir.join(format!("{}.pending", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec(payload)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, &path)?;
        sync_directory(dir)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

fn sync_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

fn drain(dir: &Path, mut deliver: impl FnMut(Value) -> bool) -> io::Result<()> {
    drain_at(dir, Utc::now(), &mut deliver)
}

fn drain_at(
    dir: &Path,
    now: DateTime<Utc>,
    mut deliver: impl FnMut(Value) -> bool,
) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // Separate from publishing: slow HTTP never holds up a newly recorded event.
    // OS locks release on process death, so another process can replay safely.
    // Delivery holds this across HTTP, so waiters sleep rather than poll.
    let _lease = private_file::lock_path_blocking(&dir.join("delivery.lock"))?;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        // A damaged file must not starve every other valid usage report.
        let payload: Value = match std::fs::read(&path)
            .map_err(io::Error::other)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        {
            Ok(payload) => payload,
            Err(error) => {
                logging::warn(&format!("unreadable usage telemetry outbox event: {error}"));
                continue;
            }
        };
        if payload["event"] != "usage_report" {
            continue;
        }
        // Preserve the original bytes for inspection, but do not spend network
        // time retrying records the server can no longer accept.
        if expired(&payload, now) {
            warn_expired();
            continue;
        }
        if deliver(payload) {
            std::fs::remove_file(path)?;
            sync_directory(dir)?;
        }
    }
    Ok(())
}

fn clear(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let _lease = private_file::lock_path(&dir.join("delivery.lock"))?;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if matches!(
            path.extension().and_then(|value| value.to_str()),
            Some("json" | "pending")
        ) {
            std::fs::remove_file(path)?;
        }
    }
    sync_directory(dir)
}

#[cfg(not(test))]
pub(super) fn clear_pending() {
    if let Ok(dir) = directory()
        && let Err(error) = clear(&dir)
    {
        logging::warn(&format!(
            "could not remove opted-out usage telemetry backlog: {error}"
        ));
    }
}

#[cfg(not(test))]
pub(super) fn wake() {
    static WORKER: OnceLock<Option<SyncSender<()>>> = OnceLock::new();
    let sender = WORKER.get_or_init(|| {
        let (sender, receiver) = sync_channel(1);
        std::thread::Builder::new()
            .name("jcode-usage-outbox".into())
            .spawn(move || {
                loop {
                    if !is_enabled() {
                        // Opt-out intentionally deletes unsent telemetry rather
                        // than retaining it for a future opt-in.
                        clear_pending();
                    }
                    if is_enabled()
                        && let Ok(dir) = directory()
                        && let Err(error) = drain(&dir, |payload| {
                            is_enabled() && post_payload_with_retry(payload, ASYNC_SEND_TIMEOUT)
                        })
                    {
                        logging::warn(&format!("usage telemetry outbox replay failed: {error}"));
                    }
                    // A bounded notification channel cannot lose events: events are
                    // already on disk, and a periodic scan also covers process restarts.
                    if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) =
                        receiver.recv_timeout(Duration::from_secs(30))
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(sender)
    });
    if let Some(sender) = sender {
        let _ = sender.try_send(());
    }
}

#[cfg(not(test))]
pub(super) fn has_pending() -> bool {
    is_enabled()
        && directory()
            .ok()
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .is_some_and(|mut entries| {
                entries.any(|entry| {
                    entry.ok().is_some_and(|entry| {
                        entry.path().extension().and_then(|value| value.to_str()) == Some("json")
                    })
                })
            })
}

#[cfg(not(test))]
pub(super) fn enqueue(payload: Value) -> bool {
    match directory().and_then(|dir| persist(&dir, &payload)) {
        Ok(()) => {
            wake();
            true
        }
        Err(error) => {
            // Do not silently downgrade to a volatile queue and pretend the
            // spend signal was safely recorded.
            logging::warn(&format!("could not persist usage telemetry: {error}"));
            false
        }
    }
}

#[cfg(test)]
mod tests;
