// Purpose: Deduplicate sidecar extraction by session and project and record successful transcript checkpoints.
// Invariants: Serialize work on the same checkpoint and graph writes without holding the writer lock during inference.
// Outbound module/file tree:
// crates/jcode-base/src/memory/extraction.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/extraction_tests.rs
// ├── crates/jcode-base/src/memory/graph_store.rs
// ├── crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/memory/extraction.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/extraction_tests.rs
// └── crates/jcode-base/src/memory_agent.rs
//! Purpose: Deduplicate extraction per session/project while allowing unrelated sidecar calls concurrently.
use super::*;
use crate::sidecar::Sidecar;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, Weak};

#[cfg(test)]
#[path = "extraction_tests.rs"]
mod tests;

type ExtractionLocks = HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>;
static EXTRACTION_LOCKS: LazyLock<Mutex<ExtractionLocks>> = LazyLock::new(Default::default);
static EXTRACTION_WRITES: Mutex<()> = Mutex::new(());

fn extraction_lock(checkpoint: &std::path::Path) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = match EXTRACTION_LOCKS.lock() {
        Ok(locks) => locks,
        Err(error) => {
            crate::logging::warn("Recovering the poisoned memory extraction lock registry");
            error.into_inner()
        }
    };
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(checkpoint).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(checkpoint.into(), Arc::downgrade(&lock));
    lock
}

impl MemoryManager {
    /// Extract memories from a session transcript using the configured sidecar.
    pub async fn extract_from_transcript(
        &self,
        transcript: &str,
        session_id: &str,
    ) -> Result<Vec<String>> {
        if !memory_llm_judge_available() {
            crate::logging::info("Memory transcript extraction skipped: LLM judge unavailable");
            return Ok(Vec::new());
        }

        let scope = serde_json::to_vec(&(session_id, &self.project_dir))?;
        let checkpoint = storage::jcode_dir()?
            .join("memory/extraction-checkpoints")
            .join(format!("{:x}.json", Sha256::digest(scope)));
        let lock = extraction_lock(&checkpoint);
        let _extraction_guard = lock.lock().await;
        let transcript_hash = format!("{:x}", Sha256::digest(transcript.as_bytes()));
        match storage::read_json::<String>(&checkpoint) {
            Ok(previous) if previous == transcript_hash => return Ok(Vec::new()),
            Ok(_) => {}
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) => {}
            Err(error) => crate::logging::warn(&format!(
                "Ignoring unreadable memory extraction checkpoint: {error}"
            )),
        }

        let sidecar = match crate::session::Session::load_startup_stub(session_id) {
            Ok(session) => Sidecar::for_session(&session),
            Err(error) => {
                crate::logging::debug(&format!(
                    "Memory extraction uses the default sidecar without session metadata: {error}"
                ));
                Sidecar::new()
            }
        };
        let extracted = sidecar.extract_memories(transcript).await?;

        // Different checkpoints may share a project graph; serialize only its writes.
        let _write_guard = match EXTRACTION_WRITES.lock() {
            Ok(guard) => guard,
            Err(error) => {
                crate::logging::warn("Recovering the poisoned memory extraction writer");
                error.into_inner()
            }
        };
        let mut ids = Vec::new();
        for memory in extracted {
            let category: MemoryCategory = match memory.category.parse() {
                Ok(category) => category,
                Err(error) => {
                    crate::logging::debug(&format!(
                        "Storing an unknown extraction category as a fact: {error}"
                    ));
                    MemoryCategory::Fact
                }
            };
            let trust = match memory.trust.as_str() {
                "high" => TrustLevel::High,
                "medium" => TrustLevel::Medium,
                _ => TrustLevel::Low,
            };

            let entry = MemoryEntry::new(category, memory.content)
                .with_source(session_id)
                .with_trust(trust);

            // Store in project scope by default
            let id = self.remember_project(entry)?;
            ids.push(id);
        }

        storage::write_json(&checkpoint, &transcript_hash)?;
        Ok(ids)
    }
}
