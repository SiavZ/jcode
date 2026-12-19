// Purpose: Select the highest scored or ordered items with a bounded heap and return them in descending order.
// Invariants: Return immediately for a zero limit. Use input ordinals to order ties and total_cmp to sort floating scores.
// Outbound module/file tree:
// crates/jcode-memory-types/src/ranking.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-memory-types/src/ranking.rs
// ├── crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-embedding/src/lib.rs
// ├── crates/jcode-memory-types/src/graph.rs
// ├── crates/jcode-memory-types/src/lib.rs
// └── crates/jcode-memory-types/src/store.rs
use std::cmp::Reverse;
use std::collections::BinaryHeap;

struct TopKItem<T> {
    score: f32,
    ordinal: usize,
    value: T,
}

impl<T> PartialEq for TopKItem<T> {
    fn eq(&self, other: &Self) -> bool {
        self.score.to_bits() == other.score.to_bits() && self.ordinal == other.ordinal
    }
}

impl<T> Eq for TopKItem<T> {}

impl<T> PartialOrd for TopKItem<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for TopKItem<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| self.ordinal.cmp(&other.ordinal))
    }
}

pub fn top_k_by_score<T, I>(items: I, limit: usize) -> Vec<(T, f32)>
where
    I: IntoIterator<Item = (T, f32)>,
{
    if limit == 0 {
        return Vec::new();
    }

    let mut heap: BinaryHeap<Reverse<TopKItem<T>>> = BinaryHeap::new();

    for (ordinal, (value, score)) in items.into_iter().enumerate() {
        let candidate = Reverse(TopKItem {
            score,
            ordinal,
            value,
        });

        if heap.len() < limit {
            heap.push(candidate);
            continue;
        }

        let replace = heap
            .peek()
            .map(|smallest| score > smallest.0.score)
            .unwrap_or(false);
        if replace {
            heap.pop();
            heap.push(candidate);
        }
    }

    let mut results: Vec<_> = heap
        .into_iter()
        .map(|Reverse(item)| (item.value, item.score, item.ordinal))
        .collect();
    results.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    results
        .into_iter()
        .map(|(value, score, _)| (value, score))
        .collect()
}

#[derive(Debug)]
struct TopKOrdItem<T, K> {
    key: K,
    ordinal: usize,
    value: T,
}

impl<T, K: Ord> PartialEq for TopKOrdItem<T, K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.ordinal == other.ordinal
    }
}

impl<T, K: Ord> Eq for TopKOrdItem<T, K> {}

impl<T, K: Ord> PartialOrd for TopKOrdItem<T, K> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<T, K: Ord> Ord for TopKOrdItem<T, K> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key
            .cmp(&other.key)
            .then_with(|| self.ordinal.cmp(&other.ordinal))
    }
}

pub fn top_k_by_ord<T, K, I>(items: I, limit: usize) -> Vec<(T, K)>
where
    I: IntoIterator<Item = (T, K)>,
    K: Ord,
{
    if limit == 0 {
        return Vec::new();
    }

    let mut heap: BinaryHeap<Reverse<TopKOrdItem<T, K>>> = BinaryHeap::new();

    for (ordinal, (value, key)) in items.into_iter().enumerate() {
        let candidate = Reverse(TopKOrdItem {
            key,
            ordinal,
            value,
        });

        if heap.len() < limit {
            heap.push(candidate);
            continue;
        }

        let replace = heap
            .peek()
            .map(|smallest| candidate.0.key > smallest.0.key)
            .unwrap_or(false);
        if replace {
            heap.pop();
            heap.push(candidate);
        }
    }

    let mut results: Vec<_> = heap
        .into_iter()
        .map(|Reverse(item)| (item.value, item.key, item.ordinal))
        .collect();
    results.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    results
        .into_iter()
        .map(|(value, key, _)| (value, key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_k_by_score_keeps_highest_scores_in_order() {
        let ranked = top_k_by_score([("a", 1.0), ("b", 3.0), ("c", 2.0)], 2);
        assert_eq!(ranked, vec![("b", 3.0), ("c", 2.0)]);
    }

    #[test]
    fn top_k_by_ord_keeps_highest_keys_in_order() {
        let ranked = top_k_by_ord([("a", 1), ("b", 3), ("c", 2)], 2);
        assert_eq!(ranked, vec![("b", 3), ("c", 2)]);
    }

    #[test]
    fn top_k_preserves_ties_and_nonfinite_order() {
        let hits = top_k_by_score(
            [
                ("nan", f32::NAN),
                ("first", 1.0),
                ("second", 1.0),
                ("low", f32::NEG_INFINITY),
                ("high", f32::INFINITY),
                ("equal", 1.0),
            ],
            4,
        );
        assert!(hits[0].1.is_nan());
        assert_eq!(
            hits[1..],
            [("high", f32::INFINITY), ("first", 1.0), ("second", 1.0)]
        );
    }

    #[test]
    fn top_k_zero_limit_is_empty() {
        assert!(top_k_by_score([("a", 1.0)], 0).is_empty());
        assert!(top_k_by_ord([("a", 1)], 0).is_empty());
    }
}
