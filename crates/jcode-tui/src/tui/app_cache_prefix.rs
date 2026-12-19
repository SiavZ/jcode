// Purpose: Determine whether the checked static prompt and message prefix survived a request change.
// Invariants: Require complete hash vectors and matching system and tool identities before comparing prefixes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app_cache_prefix.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// └── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app_cache_prefix.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// └── crates/jcode-tui/src/tui/app/tests/cache_diagnostics.rs
// Purpose: Check whether a KV cache request kept its checked prompt prefix unchanged.
use super::*;

impl App {
    pub(super) fn kv_cache_checked_prefix_unchanged(request: &PendingKvCacheRequest) -> bool {
        let Some((previous, current)) = request
            .baseline
            .as_ref()
            .and_then(|baseline| baseline.signature.as_ref())
            .zip(request.signature.as_ref())
        else {
            return false;
        };
        previous.message_count > 0
            && previous.system_static_hash != 0
            && previous.tools_hash != 0
            && previous.message_hashes.len() == previous.message_count
            && current.message_hashes.len() == current.message_count
            && current.system_static_hash == previous.system_static_hash
            && current.tools_hash == previous.tools_hash
            && current.tool_count == previous.tool_count
            && Self::kv_cache_signatures_prefix_match(current, previous)
    }
}
