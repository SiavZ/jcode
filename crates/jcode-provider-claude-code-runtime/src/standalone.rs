// Purpose: Record initialization failures for standalone SDK callers without a persisted Jcode transcript.
// Invariants: These records are never interpreted as session admissions.
use super::*;

#[derive(Serialize, serde::Deserialize)]
pub(crate) struct Unread {
    version: u8,
    positions: Vec<usize>,
    digest: u64,
}

impl Unread {
    pub fn record(messages: &[Message], prior: &[usize], start: usize) -> Option<Self> {
        let positions: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| !is_reminder(m))
            .enumerate()
            .filter_map(|(pos, (i, m))| {
                let fresh = i >= start || prior.contains(&i);
                (fresh && is_input(m) && !is_wake(m)).then_some(pos)
            })
            .collect();
        let mut proof = Self {
            version: 1,
            positions,
            digest: 0,
        };
        proof.digest = proof.resolve(messages)?.1;
        Some(proof)
    }

    fn resolve(&self, messages: &[Message]) -> Option<(Vec<usize>, u64)> {
        let indices: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| !is_reminder(m))
            .enumerate()
            .filter_map(|(pos, (i, _))| self.positions.binary_search(&pos).is_ok().then_some(i))
            .collect();
        let end = *indices.last()?;
        if indices.len() != self.positions.len() {
            return None;
        }
        let mut hash = prefix(&messages[..=end]);
        for &i in &indices {
            if serde_json::to_writer(&mut hash, &messages[i].timestamp).is_err() {
                return None;
            }
        }
        Some((indices, hash.digest()))
    }

    pub fn matching(&self, messages: &[Message]) -> Option<Vec<usize>> {
        let (indices, digest) = self.resolve(messages)?;
        (self.version == 1 && digest == self.digest).then_some(indices)
    }
}
