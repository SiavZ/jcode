// Purpose: Read little-endian integers and byte slices sequentially from a serialized session search index.
// Invariants: Every read is bounds-checked and a short buffer fails with a truncated index file error instead of panicking.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_index/cursor.rs
// └── external: anyhow [runtime]
use anyhow::{Context, Result};

pub(super) struct Cursor<'a> {
    raw: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(raw: &'a [u8]) -> Self {
        Self { raw, pos: 0 }
    }

    pub(super) fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|&end| end <= self.raw.len())
            .context("truncated index file")?;
        let slice = &self.raw[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(super) fn read_u16(&mut self) -> Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub(super) fn read_u32(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(super) fn read_u64(&mut self) -> Result<u64> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }
}
