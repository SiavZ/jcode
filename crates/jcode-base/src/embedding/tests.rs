// Purpose: Check vector ordering, load retry expiry and idle unloading without loading model artifacts.
// Invariants: Repeated failures cannot extend the retry deadline indefinitely and unloading an empty cache is harmless.
// Outbound module/file tree:
// crates/jcode-base/src/embedding/tests.rs
// ├── crates/jcode-base/src/embedding.rs
// └── external: anyhow [test]
use super::*;

#[test]
fn test_cosine_similarity() {
    let a = vec![1.0, 0.0, 0.0];
    let b = vec![1.0, 0.0, 0.0];
    assert!((cosine_similarity(&a, &b) - 1.0).abs() < 0.001);

    let c = vec![0.0, 1.0, 0.0];
    assert!((cosine_similarity(&a, &c) - 0.0).abs() < 0.001);

    let d = vec![-1.0, 0.0, 0.0];
    assert!((cosine_similarity(&a, &d) - (-1.0)).abs() < 0.001);
}

#[test]
fn test_find_similar() {
    let query = vec![1.0, 0.0, 0.0];
    let candidates = vec![
        vec![1.0, 0.0, 0.0],
        vec![0.9, 0.1, 0.0],
        vec![0.0, 1.0, 0.0],
        vec![-1.0, 0.0, 0.0],
    ];

    let candidates: Vec<Vec<f32>> = candidates
        .into_iter()
        .map(|v| {
            let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.into_iter().map(|x| x / norm).collect()
        })
        .collect();

    let results = find_similar(&query, &candidates, 0.5, 10);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].0, 0);
}

#[test]
fn transient_load_failure_expires_even_after_repeated_calls() {
    let mut failure = None;
    let result = load_with_retry::<()>(&mut failure, || anyhow::bail!("temporary"));
    assert!(result.is_err());
    assert!(load_with_retry::<()>(&mut failure, || panic!("too early")).is_err());
    failure.as_mut().unwrap().0 -= LOAD_RETRY_DELAY;
    assert_eq!(load_with_retry(&mut failure, || Ok(42)).unwrap(), 42);
    assert!(failure.is_none());
}

#[test]
fn test_idle_unload_noop_when_not_loaded() {
    if let Ok(mut cache) = embedder_cache().lock() {
        *cache = EmbedderCache::default();
    }
    assert!(!maybe_unload_if_idle(Duration::from_secs(1)));
}
