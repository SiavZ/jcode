// Purpose: Write JSON, bytes and environment entries, append JSON lines, refresh stamps and recover corrupt JSON from backup.
// Invariants: Run the test-home guard before atomic writes, harden secret paths before publication and propagate primary read errors.
// Outbound module/file tree:
// crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-core/src/fs.rs
// ├── crates/jcode-storage/src/atomic_write_tests.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: rand [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_labels.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/backups.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/server_smoke.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-storage/src/atomic_write_tests.rs
// ├── crates/jcode-storage/src/env_file_tests.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
use crate::assert_test_process_spares_real_jcode_home;
use anyhow::Result;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{ErrorKind, Write};
use std::path::Path;

pub fn ensure_dir(path: &Path) -> Result<()> {
    if !path.exists() {
        std::fs::create_dir_all(path)?;
        jcode_core::fs::set_directory_permissions_owner_only(path)?;
    }
    Ok(())
}

pub fn write_text_secret(path: &Path, content: &str) -> Result<()> {
    write_bytes_inner(path, content.as_bytes(), true, true)
}

pub fn upsert_env_file_value(path: &Path, env_key: &str, value: Option<&str>) -> Result<()> {
    let mut key_bytes = env_key.bytes();
    let key_is_safe = key_bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && key_bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if !key_is_safe {
        anyhow::bail!("invalid environment variable name");
    }
    if value.is_some_and(|value| value.contains(['\r', '\n'])) {
        anyhow::bail!("environment variable value cannot contain a newline");
    }

    let existing = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let prefix = format!("{}=", env_key);

    let mut lines = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        if line.starts_with(&prefix) {
            replaced = true;
            if let Some(value) = value {
                lines.push(format!("{}={}", env_key, value));
            }
        } else {
            lines.push(line.to_string());
        }
    }

    if !replaced && let Some(value) = value {
        lines.push(format!("{}={}", env_key, value));
    }

    let mut content = lines.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }
    write_text_secret(path, &content)
}

pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, true, false)
}

pub fn write_json_secret<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, true, true)
}

/// Fast JSON write: atomic rename but no fsync. Good for frequent saves where
/// durability on power loss is not critical (e.g., session saves during tool execution).
/// Data is still safe against process crashes (atomic rename protects against partial writes).
pub fn write_json_fast<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, false, false)
}

/// Atomically write raw bytes to `path` (temp file + rename), fsync'd for
/// durability. Used for editing user config files where a torn write would be
/// catastrophic.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    write_bytes_inner(path, bytes, true, false)
}

#[cfg(feature = "test-support")]
thread_local! {
    /// Synced writes of this thread. A sync leaves no trace a test could read.
    pub static SYNCED_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn write_json_inner<T: Serialize + ?Sized>(
    path: &Path,
    value: &T,
    durable: bool,
    secret: bool,
) -> Result<()> {
    // Serialize directly into the atomic temporary file. Materializing the
    // entire JSON document first duplicates large transcripts and picker indexes
    // on every save and leaves those transient allocations in allocator arenas.
    write_atomic_inner(path, durable, secret, |writer| {
        serde_json::to_writer(writer, value)?;
        Ok(())
    })
}

fn write_bytes_inner(path: &Path, bytes: &[u8], durable: bool, secret: bool) -> Result<()> {
    write_atomic_inner(path, durable, secret, |writer| {
        writer.write_all(bytes)?;
        Ok(())
    })
}

fn remove_if_present(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != ErrorKind::NotFound
    {
        eprintln!("Could not remove {}: {error}", path.display());
    }
}

fn write_atomic_inner(
    path: &Path,
    durable: bool,
    secret: bool,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> Result<()>,
) -> Result<()> {
    assert_test_process_spares_real_jcode_home(path);
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
        if secret {
            // Writes remain strict even though read-time legacy repair is
            // deferred on Windows. Harden the container before any secret
            // bytes are created so a permissive inherited ACL is never
            // published, even briefly.
            jcode_core::fs::set_directory_permissions_owner_only(parent)?;
        }
    }

    let pid = std::process::id();
    let nonce: u64 = rand::random();
    let tmp_path = path.with_extension(format!("tmp.{}.{}", pid, nonce));

    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp_path)?;
        if secret {
            jcode_core::fs::set_permissions_owner_only(&tmp_path)?;
        }
        let mut writer = std::io::BufWriter::new(file);
        write(&mut writer)?;
        let file = writer
            .into_inner()
            .map_err(|e| anyhow::anyhow!("flush failed: {}", e))?;

        if durable {
            file.sync_all()?;
            #[cfg(feature = "test-support")]
            SYNCED_WRITES.set(SYNCED_WRITES.get() + 1);
        }

        if path.exists() {
            let bak_path = path.with_extension("bak");
            if secret {
                jcode_core::fs::set_permissions_owner_only(path)?;
            }
            // Preserve the previous version as .bak without ever leaving the
            // primary path missing. On Unix, rename(tmp, path) atomically
            // replaces the destination, so the backup can be a hard link to
            // the old inode: concurrent readers always see either the old or
            // the new content, never ENOENT. (The old rename-away approach
            // opened a window where the primary did not exist, which made
            // concurrent load-all style readers silently drop entries, e.g.
            // self-dev build requests "disappearing" from the queue.)
            remove_if_present(&bak_path);
            #[cfg(unix)]
            let backup = std::fs::hard_link(path, &bak_path);
            // On Windows, rename fails when the destination exists, so the
            // primary must be moved away first; the brief missing window is
            // unavoidable without platform-specific replace APIs.
            #[cfg(not(unix))]
            let backup = std::fs::rename(path, &bak_path);
            if let Err(error) = backup {
                eprintln!("Could not create backup {}: {error}", bak_path.display());
            }
            if secret && bak_path.exists() {
                jcode_core::fs::set_permissions_owner_only(&bak_path)?;
            }
        }

        std::fs::rename(&tmp_path, path)?;
        if secret {
            jcode_core::fs::set_permissions_owner_only(path)?;
        }

        #[cfg(unix)]
        if durable {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            if let Err(error) = std::fs::File::open(parent).and_then(|dir| dir.sync_all()) {
                eprintln!(
                    "Could not sync directory {} after write: {error}",
                    parent.display()
                );
            }
        }

        Ok(())
    })();

    if result.is_err() {
        remove_if_present(&tmp_path);
    }

    result
}

pub enum StorageRecoveryEvent<'a> {
    CorruptPrimary {
        path: &'a Path,
        error: &'a serde_json::Error,
    },
    RecoveredFromBackup {
        backup_path: &'a Path,
    },
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    read_json_with_recovery_handler(path, |event| match event {
        StorageRecoveryEvent::CorruptPrimary { path, error } => {
            eprintln!(
                "Corrupt JSON at {}, trying backup: {}",
                path.display(),
                error
            );
        }
        StorageRecoveryEvent::RecoveredFromBackup { backup_path } => {
            eprintln!("Recovered from backup: {}", backup_path.display());
        }
    })
}

pub fn read_json_with_recovery_handler<T, F>(path: &Path, mut on_recovery: F) -> Result<T>
where
    T: DeserializeOwned,
    F: FnMut(StorageRecoveryEvent<'_>),
{
    let data = std::fs::read(path)?;
    match serde_json::from_slice(&data) {
        Ok(val) => Ok(val),
        Err(e) => {
            let bak_path = path.with_extension("bak");
            if bak_path.try_exists()? {
                on_recovery(StorageRecoveryEvent::CorruptPrimary { path, error: &e });
                let bak_data = std::fs::read(&bak_path)?;
                match serde_json::from_slice(&bak_data) {
                    Ok(val) => {
                        on_recovery(StorageRecoveryEvent::RecoveredFromBackup {
                            backup_path: &bak_path,
                        });
                        if let Err(error) = std::fs::copy(&bak_path, path) {
                            eprintln!(
                                "Recovered JSON but could not restore {}: {error}",
                                path.display()
                            );
                        }
                        Ok(val)
                    }
                    Err(bak_err) => Err(anyhow::anyhow!(
                        "Corrupt JSON at {} ({}), backup also corrupt ({})",
                        path.display(),
                        e,
                        bak_err
                    )),
                }
            } else {
                Err(anyhow::anyhow!("Corrupt JSON at {}: {}", path.display(), e))
            }
        }
    }
}

/// Fast append of a single JSON value followed by a newline.
/// Intended for append-only journals where per-write fsync is not required.
///
/// The entire line (value + trailing newline) is serialized into one buffer
/// and appended with a single `write_all`. Streaming the serializer straight
/// into the file issued many small writes, so a concurrent reader (or a
/// process killed mid-append) could observe a torn half-line, and two
/// concurrent appenders could interleave fragments. A single `O_APPEND` write
/// of the complete line keeps each journal line intact.
pub fn append_json_line_fast<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }

    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(&line)?;
    Ok(())
}

/// Bring earlier fast writes to the disk itself, so that they survive a power
/// loss. All `files` are in one directory. One that does not exist is skipped.
pub fn sync_written(files: &[&Path]) -> Result<()> {
    for file in files {
        // Windows syncs only through a handle that may write.
        match std::fs::OpenOptions::new().append(true).open(file) {
            Ok(file) => file.sync_all()?,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        #[cfg(feature = "test-support")]
        SYNCED_WRITES.set(SYNCED_WRITES.get() + 1);
    }
    // The names too: a first journal line creates its file.
    #[cfg(unix)]
    if let Some(parent) = files.first().and_then(|file| file.parent()) {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Touch a throttle/activity stamp file with a non-empty payload so its mtime
/// advances reliably on all filesystems (including Windows, where writing `b""`
/// truncates without issuing a `WriteFile` call).
pub fn touch_stamp(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, b"1")
}

#[cfg(test)]
#[path = "atomic_write_tests.rs"]
mod atomic_write_tests;

#[test]
fn env_upsert_preserves_invalid_utf8() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    let original = b"OTHER=\xff\n";
    std::fs::write(&path, original)?;
    assert!(upsert_env_file_value(&path, "KEY", Some("new")).is_err());
    assert_eq!(std::fs::read(path)?, original.as_slice());
    Ok(())
}
