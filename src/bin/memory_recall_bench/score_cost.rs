// Purpose: Store model scores with their cost per turn.
// Invariants: An old cache without cost reports an unknown cost, not zero.
// Outbound module/file tree:
// src/bin/memory_recall_bench/score_cost.rs
// ├── external: anyhow [test]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
#[cfg(test)]
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(super) type ScoreMap = HashMap<String, Vec<(String, f32)>>;
pub(super) type TurnCost = (usize, usize, usize);

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum ScoreCache {
    Measured {
        scores: ScoreMap,
        cost_per_turn: TurnCost,
    },
    Legacy(ScoreMap),
}

impl ScoreCache {
    pub(super) fn into_parts(self) -> (ScoreMap, Option<TurnCost>) {
        match self {
            Self::Measured {
                scores,
                cost_per_turn,
            } => (scores, Some(cost_per_turn)),
            Self::Legacy(scores) => (scores, None),
        }
    }
}

// Samples per query exclude transport retries. Character totals already include all samples.
pub(super) fn llm_cost_per_turn(
    queries: usize,
    samples: usize,
    prompt_chars: usize,
    output_chars: usize,
) -> TurnCost {
    if queries == 0 {
        return (0, 0, 0);
    }
    (
        samples,
        prompt_chars / queries / 4,
        output_chars / queries / 4,
    )
}

#[test]
fn ensemble_cost_counts_each_sample_once_per_query() -> Result<()> {
    let scores = ScoreMap::from([("q".into(), vec![("a".into(), 1.0)])]);
    let legacy: ScoreCache = serde_json::from_str(r#"{"q":[["a",1.0]]}"#)?;
    assert_eq!(legacy.into_parts(), (scores.clone(), None));
    for samples in [1, 3] {
        let queries = 5;
        let calls = queries * samples;
        let (per_turn, prompt, output) = llm_cost_per_turn(queries, samples, calls * 80, calls * 8);
        assert_eq!(per_turn * queries, calls);
        assert_eq!((prompt, output), (20 * samples, 2 * samples));
        let cost_per_turn = (per_turn, prompt, output);
        let cache = ScoreCache::Measured {
            scores: scores.clone(),
            cost_per_turn,
        };
        let cached: ScoreCache = serde_json::from_slice(&serde_json::to_vec(&cache)?)?;
        assert_eq!(cached.into_parts(), (scores.clone(), Some(cost_per_turn)));
    }
    assert_eq!(llm_cost_per_turn(0, 3, 0, 0), (0, 0, 0));
    Ok(())
}
