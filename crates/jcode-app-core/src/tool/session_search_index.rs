// Purpose: Cache per-file Bloom filters, refresh changed entries in parallel and persist the versioned index.
// Invariants: Preserve candidate recall for unreadable files, overflow and long terms and replace the index via a temporary file.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-app-core/src/tool/session_search_index/cursor.rs
// ├── crates/jcode-app-core/src/tool/session_search_index/tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_index_normalization_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-session-types/src/search.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search_index/tests.rs
// └── crates/jcode-app-core/src/tool/session_search_index_normalization_tests.rs
//! Incremental hashed-token index used by `session_search` to pre-filter
//! candidate files before any expensive parsing.
//!
//! One index is kept per session store (jcode, codex, claude, ...). Each entry
//! records the file's identity (key, mtime, size) plus a Bloom filter over the
//! FNV-1a hashes of its search tokens. On rebuild, entries whose identity is
//! unchanged are reused as-is, so only new or modified files are re-read and
//! re-tokenized.
//!
//! The index is a *candidate pre-filter*: downstream scoring re-verifies every
//! candidate against the real file contents, so false positives only cost a
//! little extra verification work and can never change results. That makes a
//! Bloom filter the structurally right representation. The previous format
//! stored every token hash exactly (`Arc<[u32]>`, 4 bytes/token), which
//! resident-heap profiling measured at ~32 MB on a real store; at
//! [`BLOOM_BITS_PER_TOKEN`] bits/token the same recall costs ~4x less memory
//! with a ~2-3% false-positive rate, and membership probes are O(k) instead
//! of O(log n).

use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Tokens longer than this are dropped from the index (they are almost always
/// hashes or base64 blobs). Query terms longer than this match every entry so
/// recall is preserved.
pub const MAX_INDEX_TOKEN_LEN: usize = 32;
/// Entries with more unique tokens than this are marked overflow and always
/// treated as candidates.
pub const MAX_TOKENS_PER_FILE: usize = 200_000;
const MAGIC: &[u8; 4] = b"JSIX";
/// Version 2 switched per-entry token storage from exact sorted hash sets to
/// Bloom filters. Version-1 files fail to load and are rebuilt from scratch,
/// which is the standard refresh path for this index.
const VERSION: u32 = 2;
const INDEX_THREADS: usize = 8;

/// Bloom sizing: bits per distinct token. 8 bits/token with [`BLOOM_HASHES`]
/// probes gives a ~2-3% per-term false-positive rate, which is negligible for
/// a verified pre-filter while shrinking resident size 4x vs exact u32 sets.
const BLOOM_BITS_PER_TOKEN: usize = 8;
/// Number of Bloom probe positions per token (k). k=4 is near-optimal for
/// 8 bits/token (k* = ln2 * bits/token ≈ 5.5; 4 keeps probes cheap and the
/// difference is <1% FPR).
const BLOOM_HASHES: u32 = 4;

static INDEX_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<TokenHashIndex>>>> = OnceLock::new();

/// Snapshot of the resident index cache for memory attribution:
/// `(index_count, entry_count, approx_resident_bytes)`.
pub fn cache_memory_stats() -> (usize, usize, usize) {
    let Some(cache) = INDEX_CACHE.get() else {
        return (0, 0, 0);
    };
    let Ok(guard) = cache.lock() else {
        return (0, 0, 0);
    };
    let mut entries = 0usize;
    let mut bytes = 0usize;
    for index in guard.values() {
        entries += index.entries.len();
        bytes += index.approx_resident_bytes();
    }
    (guard.len(), entries, bytes)
}

/// Identity of one indexable file (or file group) inside a store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexFileSpec {
    /// Stable key, usually the file path or session id.
    pub key: String,
    pub mtime_ms: u64,
    pub size: u64,
}

#[derive(Debug, Clone)]
struct IndexEntry {
    key: String,
    mtime_ms: u64,
    size: u64,
    overflow: bool,
    /// Bloom filter over the entry's token hashes; see [`TokenBloom`].
    tokens: TokenBloom,
}

/// Compact token-membership filter for one indexed file.
///
/// Sized from the distinct-token count at [`BLOOM_BITS_PER_TOKEN`] bits/token
/// (rounded up to a power-of-two word count so probe positions reduce with a
/// mask instead of a modulo). Shared via `Arc` so incremental rebuilds reuse
/// unchanged entries without copying filter bits.
#[derive(Debug, Clone, Default)]
struct TokenBloom {
    /// Number of distinct tokens inserted, kept for size accounting/tests.
    token_count: u32,
    bits: Arc<[u64]>,
}

impl TokenBloom {
    /// Build a filter from deduplicated token hashes.
    fn from_hashes(hashes: &[u32]) -> Self {
        if hashes.is_empty() {
            return Self::default();
        }
        let min_bits = hashes.len().saturating_mul(BLOOM_BITS_PER_TOKEN).max(64);
        let words = (min_bits / 64).next_power_of_two();
        let mut bits = vec![0u64; words];
        let mask = (words as u64 * 64) - 1;
        for &hash in hashes {
            for probe in Self::probe_positions(hash) {
                let bit = probe & mask;
                bits[(bit / 64) as usize] |= 1u64 << (bit % 64);
            }
        }
        Self {
            token_count: hashes.len() as u32,
            bits: bits.into(),
        }
    }

    /// Might `hash` have been inserted? False positives possible, false
    /// negatives are not.
    fn contains(&self, hash: u32) -> bool {
        if self.bits.is_empty() {
            return false;
        }
        let mask = (self.bits.len() as u64 * 64) - 1;
        Self::probe_positions(hash).into_iter().all(|probe| {
            let bit = probe & mask;
            self.bits[(bit / 64) as usize] & (1u64 << (bit % 64)) != 0
        })
    }

    /// Derive [`BLOOM_HASHES`] probe positions from one 32-bit token hash via
    /// splitmix64-style mixing (double hashing: g_i = h1 + i*h2).
    fn probe_positions(hash: u32) -> [u64; BLOOM_HASHES as usize] {
        let mut x = (hash as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        let h1 = x;
        let h2 = (x >> 32) | 1; // odd so strides cover the space
        let mut probes = [0u64; BLOOM_HASHES as usize];
        for (i, probe) in probes.iter_mut().enumerate() {
            *probe = h1.wrapping_add(h2.wrapping_mul(i as u64));
        }
        probes
    }
}

#[derive(Debug, Default)]
pub struct TokenHashIndex {
    entries: Vec<IndexEntry>,
}

/// FNV-1a 32-bit hash over the token bytes.
pub fn hash_token(token: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in token.as_bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

#[cfg(test)]
#[path = "session_search_index_normalization_tests.rs"]
mod normalization_tests;

/// Tokenize searchable text into sorted unique hashes. Returns `(hashes,
/// overflowed)`.
pub fn hash_tokens_for_text(text: &str) -> (Vec<u32>, bool) {
    let tokens =
        jcode_session_types::tokenize_prelowercased_session_search_text(&text.to_lowercase());
    let mut hashes: Vec<u32> = tokens
        .iter()
        .filter(|token| token.len() <= MAX_INDEX_TOKEN_LEN)
        .map(|token| hash_token(token))
        .collect();
    hashes.sort_unstable();
    hashes.dedup();
    let overflow = hashes.len() > MAX_TOKENS_PER_FILE;
    if overflow {
        hashes.truncate(MAX_TOKENS_PER_FILE);
    }
    (hashes, overflow)
}

impl TokenHashIndex {
    /// Return spec indices that plausibly match `terms` under the
    /// `min_term_matches` threshold. Overflowed and unreadable entries are
    /// always candidates so recall never regresses.
    pub fn candidate_slots(&self, terms: &[String], min_term_matches: usize) -> Vec<usize> {
        let term_hashes: Vec<Option<u32>> = terms
            .iter()
            .map(|term| (term.len() <= MAX_INDEX_TOKEN_LEN).then(|| hash_token(term)))
            .collect();

        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if entry.overflow {
                    return true;
                }
                let matched = term_hashes
                    .iter()
                    .filter(|hash| match hash {
                        // Query term too long to be indexed: assume present.
                        None => true,
                        Some(hash) => entry.tokens.contains(*hash),
                    })
                    .count();
                matched >= min_term_matches.max(1)
            })
            .map(|(slot, _)| slot)
            .collect()
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Approximate resident bytes of this index (entries + filter bits +
    /// keys). Used by memory attribution so `server:memory` can explain the
    /// session-search cache instead of leaving it as unattributed heap.
    pub fn approx_resident_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| {
                std::mem::size_of::<IndexEntry>() + entry.key.len() + entry.tokens.bits.len() * 8
            })
            .sum()
    }

    fn matches_specs(&self, specs: &[IndexFileSpec]) -> bool {
        self.entries.len() == specs.len()
            && self.entries.iter().zip(specs).all(|(entry, spec)| {
                entry.key == spec.key && entry.mtime_ms == spec.mtime_ms && entry.size == spec.size
            })
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::with_capacity(64 + self.entries.len() * 48);
        buf.extend_from_slice(MAGIC);
        buf.extend_from_slice(&VERSION.to_le_bytes());
        buf.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for entry in &self.entries {
            let key_bytes = entry.key.as_bytes();
            buf.extend_from_slice(&(key_bytes.len() as u16).to_le_bytes());
            buf.extend_from_slice(key_bytes);
            buf.extend_from_slice(&entry.mtime_ms.to_le_bytes());
            buf.extend_from_slice(&entry.size.to_le_bytes());
            buf.push(u8::from(entry.overflow));
            buf.extend_from_slice(&entry.tokens.token_count.to_le_bytes());
            buf.extend_from_slice(&(entry.tokens.bits.len() as u32).to_le_bytes());
        }
        for entry in &self.entries {
            for word in entry.tokens.bits.iter() {
                buf.extend_from_slice(&word.to_le_bytes());
            }
        }
        let tmp = path.with_extension("bin.tmp");
        std::fs::write(&tmp, &buf)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)?;
        let mut cursor = Cursor::new(&raw);
        if cursor.take(4)? != MAGIC {
            bail!("bad magic");
        }
        if cursor.read_u32()? != VERSION {
            bail!("version mismatch");
        }
        let entry_count = cursor.read_u32()? as usize;
        let mut metas = Vec::with_capacity(entry_count);
        for _ in 0..entry_count {
            let key_len = cursor.read_u16()? as usize;
            let key = std::str::from_utf8(cursor.take(key_len)?)
                .context("invalid key")?
                .to_string();
            let mtime_ms = cursor.read_u64()?;
            let size = cursor.read_u64()?;
            let overflow = cursor.take(1)?[0] != 0;
            let token_count = cursor.read_u32()? as usize;
            let word_count = cursor.read_u32()? as usize;
            metas.push((key, mtime_ms, size, overflow, token_count, word_count));
        }
        let mut entries = Vec::with_capacity(entry_count);
        for (key, mtime_ms, size, overflow, token_count, word_count) in metas {
            let bytes = cursor.take(word_count * 8)?;
            let bits: Vec<u64> = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|chunk| u64::from_le_bytes(*chunk))
                .collect();
            entries.push(IndexEntry {
                key,
                mtime_ms,
                size,
                overflow,
                tokens: TokenBloom {
                    token_count: token_count as u32,
                    bits: bits.into(),
                },
            });
        }
        Ok(Self { entries })
    }
}

mod cursor;
use cursor::Cursor;

/// Load, incrementally update, and persist the index at `index_path` so it
/// exactly covers `specs` (in order). `read_text` returns the searchable text
/// for one spec slot (content plus any metadata like the path); it must be
/// callable from multiple threads. Returning `None` marks the entry overflow
/// (always-candidate) so unreadable files are never silently dropped.
pub fn build_or_update(
    index_path: &Path,
    specs: &[IndexFileSpec],
    read_text: &(dyn Fn(usize) -> Option<String> + Sync),
) -> Result<Arc<TokenHashIndex>> {
    let cache = INDEX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(index) = guard.get(index_path)
        && index.matches_specs(specs)
    {
        return Ok(Arc::clone(index));
    }

    let previous = TokenHashIndex::load(index_path).unwrap_or_default();
    let mut previous_by_key: HashMap<&str, &IndexEntry> = HashMap::new();
    for entry in &previous.entries {
        previous_by_key.insert(entry.key.as_str(), entry);
    }

    // Decide which slots can reuse existing token sets.
    let mut reused: Vec<Option<IndexEntry>> = Vec::with_capacity(specs.len());
    let mut stale_slots = Vec::new();
    for (slot, spec) in specs.iter().enumerate() {
        match previous_by_key.get(spec.key.as_str()) {
            Some(entry) if entry.mtime_ms == spec.mtime_ms && entry.size == spec.size => {
                reused.push(Some((*entry).clone()));
            }
            _ => {
                reused.push(None);
                stale_slots.push(slot);
            }
        }
    }

    let rebuilt = tokenize_slots_parallel(specs, &stale_slots, read_text);
    let mut entries = Vec::with_capacity(specs.len());
    let mut rebuilt_iter = rebuilt.into_iter();
    for reusable in reused {
        match reusable {
            Some(entry) => entries.push(entry),
            // One rebuilt entry exists per stale slot by construction; if the
            // invariant ever breaks, skip the slot instead of panicking inside
            // the search path (the file is simply re-tokenized next rebuild).
            None => {
                if let Some(entry) = rebuilt_iter.next() {
                    entries.push(entry);
                }
            }
        }
    }

    let index = TokenHashIndex { entries };
    if (!stale_slots.is_empty() || previous.entries.len() != specs.len())
        && let Err(err) = index.save(index_path)
    {
        crate::logging::warn(&format!(
            "session_search index save failed for {}: {err}",
            index_path.display()
        ));
    }
    let index = Arc::new(index);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(index_path.to_path_buf(), Arc::clone(&index));
    }
    Ok(index)
}

fn tokenize_slots_parallel(
    specs: &[IndexFileSpec],
    stale_slots: &[usize],
    read_text: &(dyn Fn(usize) -> Option<String> + Sync),
) -> Vec<IndexEntry> {
    if stale_slots.is_empty() {
        return Vec::new();
    }
    let thread_count = INDEX_THREADS.min(stale_slots.len());
    let chunk_size = stale_slots.len().div_ceil(thread_count);

    let chunks: Vec<Vec<IndexEntry>> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in stale_slots.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                chunk
                    .iter()
                    .map(|&slot| {
                        let spec = &specs[slot];
                        let (tokens, overflow) = match read_text(slot) {
                            Some(text) => hash_tokens_for_text(&text),
                            // Unreadable now: keep it as always-candidate so
                            // downstream verification decides.
                            None => (Vec::new(), true),
                        };
                        IndexEntry {
                            key: spec.key.clone(),
                            mtime_ms: spec.mtime_ms,
                            size: spec.size,
                            overflow,
                            tokens: TokenBloom::from_hashes(&tokens),
                        }
                    })
                    .collect()
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_default())
            .collect()
    });

    // Rebuild order must match stale_slots order: chunks preserve it.
    chunks.into_iter().flatten().collect()
}

/// Stat helper returning `(mtime_ms, size)`, or zeros when unavailable.
pub fn stat_ms_size(path: &Path) -> (u64, u64) {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
                .unwrap_or(0);
            (mtime_ms, meta.len())
        }
        Err(_) => (0, 0),
    }
}

#[cfg(test)]
mod tests;
