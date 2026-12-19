// Purpose: Export and import last-good windows and filter saved entries for startup routing.
// Invariants: Exclude local error history from transfer and reject stale or unrecognized routing samples.
// Outbound module/file tree:
// crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/locks.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// └── crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
use super::*;

/// Cold-start routing can reuse a dated last-good quota even after the polling
/// deadline expired. Fingerprints must belong to a currently saved account;
/// unrecognized credentials and error-only zero placeholders stay excluded.
/// The caller runs outside rendering and only fills missing in-memory entries.
pub(in crate::usage) fn saved_account_last_good() -> HashMap<String, UsageData> {
    load()
        .into_iter()
        .filter_map(|(key, entry)| {
            let legacy_label = key
                .strip_prefix("label:")
                .is_some_and(|label| !label.trim().is_empty() && label != "default");
            if !legacy_label && crate::usage::credential_keys::labels_for_key(&key).is_empty() {
                return None;
            }
            let good = entry.last_good.as_ref()?;
            (age(good.fetched_unix_ms) < LAST_GOOD_MAX_AGE).then(|| (key, entry_usage(&entry)))
        })
        .collect()
}

/// Last good limits only, for shipping to another machine. Backoff and error
/// state stay local because they describe this machine's request history.
pub fn export_last_good() -> Vec<u8> {
    let map: HashMap<String, Entry> = load()
        .into_iter()
        .filter_map(|(key, entry)| {
            let good = entry
                .last_good
                .filter(|good| age(good.fetched_unix_ms) < LAST_GOOD_MAX_AGE)?;
            Some((
                key,
                Entry {
                    last_good: Some(good),
                    ..Default::default()
                },
            ))
        })
        .collect();
    serde_json::to_vec(&map).unwrap_or_else(|_| {
        crate::logging::debug("Could not serialize the usage snapshot");
        Vec::new()
    })
}

/// Adopt imported limits only where they are newer than what this machine has.
pub fn import_last_good(bytes: &[u8]) {
    let Ok(incoming) = serde_json::from_slice::<HashMap<String, Entry>>(bytes) else {
        return;
    };
    let Some(path) = path() else { return };
    let Ok(_lock) = map_lock(&path) else { return };
    let mut map = load();
    for (key, entry) in incoming {
        let Some(good) = entry.last_good else {
            continue;
        };
        let local = map.entry(key).or_default();
        if local
            .last_good
            .as_ref()
            .is_none_or(|have| have.fetched_unix_ms < good.fetched_unix_ms)
        {
            local.last_good = Some(good);
        }
    }
    if crate::storage::write_json_secret(&path, &map).is_err() {
        crate::logging::debug("Could not persist imported usage limits");
    }
}
