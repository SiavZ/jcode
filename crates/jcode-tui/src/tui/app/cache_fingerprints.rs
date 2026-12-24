// Purpose: Hash serialized inputs and compare ordered transcript prefixes for local and remote requests.
// Invariants: Compare message hashes when available and require equal counts for the aggregate fallback.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints_tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints_tests.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app_cache_prefix.rs
// └── crates/jcode-tui/src/tui/app_kv_cache_summary.rs
use super::*;

pub(super) fn stable_hash_str(value: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn stable_hash_json<T: serde::Serialize + ?Sized>(value: &T) -> u64 {
    match serde_json::to_string(value) {
        Ok(encoded) => stable_hash_str(&encoded),
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not serialize KV-cache fingerprint: {error}"
            ));
            stable_hash_str("")
        }
    }
}

pub(super) fn stable_json_len<T: serde::Serialize + ?Sized>(value: &T) -> usize {
    match serde_json::to_string(value) {
        Ok(encoded) => encoded.len(),
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not measure serialized KV-cache payload: {error}"
            ));
            0
        }
    }
}

pub(super) fn message_hashes(messages: &[Message]) -> Vec<u64> {
    messages
        .iter()
        .map(|message| stable_hash_json(&cache_relevant_message_value(message)))
        .collect()
}

pub(super) fn ratio_pct(numerator: u64, denominator: u64) -> u8 {
    if denominator == 0 {
        0
    } else {
        ((numerator as f32 / denominator as f32) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    }
}

impl App {
    pub(super) fn kv_cache_signatures_prefix_match(
        current: &KvCacheRequestSignature,
        previous: &KvCacheRequestSignature,
    ) -> bool {
        if previous.message_count > current.message_count {
            return false;
        }
        if !previous.message_hashes.is_empty() && !current.message_hashes.is_empty() {
            return current.message_hashes.len() >= previous.message_hashes.len()
                && current.message_hashes[..previous.message_hashes.len()]
                    == previous.message_hashes;
        }
        if previous.message_count == current.message_count {
            current.messages_hash == previous.messages_hash
        } else {
            false
        }
    }

    pub(super) fn kv_cache_common_prefix_messages(
        current: &KvCacheRequestSignature,
        previous: &KvCacheRequestSignature,
    ) -> usize {
        current
            .message_hashes
            .iter()
            .zip(previous.message_hashes.iter())
            .take_while(|(current, previous)| current == previous)
            .count()
    }
}

#[cfg(test)]
#[path = "cache_fingerprints_tests.rs"]
mod tests;
