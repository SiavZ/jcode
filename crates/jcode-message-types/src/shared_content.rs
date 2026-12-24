// Purpose: Share immutable content vectors and cache serialized length and metadata-keyed hashes.
// Invariants: Detach on mutation, invalidate cached measurements even for unique owners and serialize only the legacy block array.
// Outbound module/file tree:
// crates/jcode-message-types/src/shared_content.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/shared_content/tests.rs
// ├── crates/jcode-message-types/src/shared_content_bench_tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/shared_content.rs
// ├── crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-compaction-core/src/tests.rs
// ├── crates/jcode-message-types/src/content_capacity.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib_tests.rs
// ├── crates/jcode-message-types/src/message_hash_tests.rs
// ├── crates/jcode-message-types/src/message_metadata_tests.rs
// ├── crates/jcode-message-types/src/shared_content/tests.rs
// ├── crates/jcode-message-types/src/shared_content_bench_tests.rs
// └── crates/jcode-session-types/src/lib.rs
use crate::ContentBlock;
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[cfg(test)]
#[path = "shared_content_bench_tests.rs"]
mod bench_tests;

/// Shared immutable message payload, detached on the first mutation.
///
/// Transcript records, provider caches and request snapshots can retain the same
/// blocks without copying their strings. Mutating any snapshot preserves the
/// independent-value semantics of the original vector. Serialization remains a
/// plain JSON array, including legacy persisted sessions.
#[derive(Clone, Default, serde::Serialize)]
#[serde(transparent)]
pub struct SharedContent(Arc<ContentPayload>);

/// A lookup hint, not an owner. The last real user still frees all blocks.
#[derive(Clone)]
pub struct WeakSharedContent(Weak<ContentPayload>);

impl WeakSharedContent {
    pub fn is_live(&self) -> bool {
        self.0.strong_count() != 0
    }

    /// An ID match alone is never sufficient: forks may edit or redact a block
    /// in place. Only substitute backing storage for identical decoded content.
    pub fn share_if_identical(&self, content: &mut SharedContent) -> bool {
        let Some(existing) = self.0.upgrade() else {
            return false;
        };
        if existing.blocks != content.0.blocks {
            return false;
        }
        // Value equality can ignore object order and the sign of floating-point
        // zero. Preserve the exact wire representation of these opaque fields.
        for (a, b) in existing.blocks.iter().zip(&content.0.blocks) {
            let (a, b) = match (a, b) {
                (
                    ContentBlock::ToolUse { input: a, .. },
                    ContentBlock::ToolUse { input: b, .. },
                )
                | (
                    ContentBlock::ProviderNative { item: a, .. },
                    ContentBlock::ProviderNative { item: b, .. },
                ) => (a, b),
                _ => continue,
            };
            if !same_json_representation(a, b) {
                return false;
            }
        }
        content.0 = existing;
        true
    }
}

// Called only after Value equality, so shapes, lengths and scalar values match.
// Don't serialize potentially multi-MiB tool inputs just to check these cases.
fn same_json_representation(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => a
            .iter()
            .zip(b)
            .all(|((ka, va), (kb, vb))| ka == kb && same_json_representation(va, vb)),
        (Value::Array(a), Value::Array(b)) => {
            a.iter().zip(b).all(|(a, b)| same_json_representation(a, b))
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() => {
            a.as_f64().map(f64::to_bits) == b.as_f64().map(f64::to_bits)
        }
        _ => true,
    }
}

impl<'de> serde::Deserialize<'de> for SharedContent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<ContentBlock>::deserialize(deserializer).map(Self::from)
    }
}

impl std::fmt::Debug for SharedContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedContent")
            .field(&self.0.blocks)
            .field(&self.0.metrics)
            .finish()
    }
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(transparent)]
struct ContentPayload {
    blocks: Vec<ContentBlock>,
    #[serde(skip)]
    metrics: ContentMetrics,
}

impl Clone for ContentPayload {
    fn clone(&self) -> Self {
        Self {
            blocks: self.blocks.clone(),
            // COW detaches must never retain cached immutable measurements.
            metrics: ContentMetrics::default(),
        }
    }
}

#[derive(Debug, Default)]
struct ContentMetrics {
    json_bytes: OnceLock<usize>,
    message_hash: Mutex<Option<(Vec<u8>, u64)>>,
}

impl SharedContent {
    pub fn downgrade(&self) -> WeakSharedContent {
        WeakSharedContent(Arc::downgrade(&self.0))
    }

    /// Exact serialized array length, shared by immutable snapshots. Keeping a
    /// count rather than JSON bytes avoids retaining a second transcript copy.
    pub fn serialized_json_bytes(&self) -> usize {
        *self.0.metrics.json_bytes.get_or_init(|| {
            #[derive(Default)]
            struct Counter(usize);
            impl std::io::Write for Counter {
                fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                    self.0 = self.0.saturating_add(bytes.len());
                    Ok(bytes.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            let mut counter = Counter::default();
            serde_json::to_writer(&mut counter, &self.0.blocks)
                .map(|()| counter.0)
                .unwrap_or(0)
        })
    }

    pub(crate) fn record_serialized_json_bytes(&self, bytes: usize) {
        if let Err(competing_bytes) = self.0.metrics.json_bytes.set(bytes) {
            // Immutable snapshots may race to record the same measurement.
            // Keep the first value, but detect inconsistent measurements.
            debug_assert_eq!(self.0.metrics.json_bytes.get(), Some(&competing_bytes));
        }
    }

    pub(crate) fn cached_message_hash(
        &self,
        metadata: &[u8],
        compute: impl FnOnce() -> u64,
    ) -> u64 {
        if let Some((key, hash)) = &*self
            .0
            .metrics
            .message_hash
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            && key == metadata
        {
            return *hash;
        }
        // Serialization can be expensive. Do not hold the cache mutex while
        // reading a large payload or computing its hash.
        let hash = compute();
        *self
            .0
            .metrics
            .message_hash
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((metadata.to_vec(), hash));
        hash
    }

    fn mutable_payload(&mut self) -> &mut ContentPayload {
        // A shared detach copies only the vector and starts with empty metrics.
        // Unique mutations clear the existing metrics, releasing the hash key.
        let payload = Arc::make_mut(&mut self.0);
        payload.metrics.json_bytes.take();
        *payload
            .metrics
            .message_hash
            .get_mut()
            .unwrap_or_else(|e| e.into_inner()) = None;
        payload
    }

    pub fn into_vec(self) -> Vec<ContentBlock> {
        match Arc::try_unwrap(self.0) {
            Ok(payload) => payload.blocks,
            Err(payload) => payload.blocks.clone(),
        }
    }

    /// Whether two snapshots retain the same vector and payload allocations.
    pub fn shares_storage_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl From<Vec<ContentBlock>> for SharedContent {
    fn from(mut value: Vec<ContentBlock>) -> Self {
        // Older relays persisted every `images` pair as an image, even MP4s.
        // Normalize before sharing, hashing or clamping the payload. This also
        // covers gateway turn context and journal replay without copying bytes.
        for block in &mut value {
            if let ContentBlock::Image { media_type, data } = block {
                *block = ContentBlock::attachment(std::mem::take(media_type), std::mem::take(data));
            }
        }
        Self(Arc::new(ContentPayload {
            blocks: value,
            metrics: ContentMetrics::default(),
        }))
    }
}

impl From<SharedContent> for Vec<ContentBlock> {
    fn from(value: SharedContent) -> Self {
        value.into_vec()
    }
}

impl std::ops::Deref for SharedContent {
    type Target = Vec<ContentBlock>;
    fn deref(&self) -> &Self::Target {
        &self.0.blocks
    }
}

impl std::ops::DerefMut for SharedContent {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.mutable_payload().blocks
    }
}

impl AsRef<[ContentBlock]> for SharedContent {
    fn as_ref(&self) -> &[ContentBlock] {
        self.as_slice()
    }
}

impl AsMut<[ContentBlock]> for SharedContent {
    fn as_mut(&mut self) -> &mut [ContentBlock] {
        self.as_mut_slice()
    }
}

impl FromIterator<ContentBlock> for SharedContent {
    fn from_iter<T: IntoIterator<Item = ContentBlock>>(iter: T) -> Self {
        Vec::from_iter(iter).into()
    }
}

impl Extend<ContentBlock> for SharedContent {
    fn extend<T: IntoIterator<Item = ContentBlock>>(&mut self, iter: T) {
        self.mutable_payload().blocks.extend(iter);
    }
}

impl IntoIterator for SharedContent {
    type Item = ContentBlock;
    type IntoIter = std::vec::IntoIter<ContentBlock>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a> IntoIterator for &'a SharedContent {
    type Item = &'a ContentBlock;
    type IntoIter = std::slice::Iter<'a, ContentBlock>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut SharedContent {
    type Item = &'a mut ContentBlock;
    type IntoIter = std::slice::IterMut<'a, ContentBlock>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

#[cfg(test)]
mod tests;
