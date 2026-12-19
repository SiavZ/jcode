// Purpose: Simulate interrupted cache repairs, compare cosine scores and check available model outputs.
// Invariants: Keep explicit directories read-only and skip inference checks when local model files are absent.
// Outbound module/file tree:
// crates/jcode-embedding/src/tests.rs
// ├── crates/jcode-embedding/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::io::Write;

#[test]
fn interrupted_download_and_corrupt_cache_are_retryable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("model.onnx");
    let parse = |path: &Path| {
        anyhow::ensure!(std::fs::read(path)? == b"complete", "invalid model");
        Ok(())
    };
    let result = load_artifact(&path, true, parse, |file| {
        file.write_all(b"partial")?;
        anyhow::bail!("interrupted")
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);

    std::fs::write(&path, b"old partial")?;
    assert!(load_artifact(&path, true, parse, |file| Ok(file.write_all(b"bad")?)).is_err());
    assert_eq!(std::fs::read(&path)?, b"old partial");
    load_artifact(&path, true, parse, |file| {
        file.write_all(b"complete")?;
        assert_eq!(std::fs::read(&path)?, b"old partial");
        Ok(())
    })?;
    load_artifact(&path, true, parse, |_| panic!("valid cache must be reused"))
}

#[test]
fn explicit_model_directory_is_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("tokenizer.json");
    std::fs::write(&path, b"{")?;
    std::fs::write(dir.path().join("model.onnx"), b"custom model")?;
    assert!(Embedder::load_from_dir(dir.path()).is_err());
    assert_eq!(std::fs::read(&path)?, b"{");
    assert_eq!(
        std::fs::read(dir.path().join("model.onnx"))?,
        b"custom model"
    );
    Ok(())
}

#[test]
fn cosine_similarity_handles_basic_cases() {
    let a = vec![1.0, 0.0, 0.0];
    let b = vec![1.0, 0.0, 0.0];
    let c = vec![0.0, 1.0, 0.0];
    let d = vec![-1.0, 0.0, 0.0];

    assert!((cosine_similarity(&a, &b) - 1.0).abs() < 0.001);
    assert!((cosine_similarity(&a, &c) - 0.0).abs() < 0.001);
    assert!((cosine_similarity(&a, &d) - (-1.0)).abs() < 0.001);
}

#[test]
fn find_similar_returns_only_top_k_sorted_hits() {
    let query = vec![1.0, 0.0, 0.0];
    let candidates = vec![
        vec![0.2, 0.0, 0.0],
        vec![0.9, 0.0, 0.0],
        vec![0.7, 0.0, 0.0],
        vec![0.8, 0.0, 0.0],
    ];

    let hits = find_similar(&query, &candidates, 0.1, 2);

    assert_eq!(hits, vec![(1, 0.9), (3, 0.8)]);
}

fn related_beats_unrelated(model_dir: &Path) {
    let e = Embedder::load_from_dir(model_dir).expect("load model");
    let q = e.embed("how do I set the cargo build profile").unwrap();
    let related = e.embed("The build uses the selfdev cargo profile").unwrap();
    let unrelated = e.embed("Bees pollinate flowers in spring").unwrap();
    let sim_rel = cosine_similarity(&q, &related);
    let sim_unrel = cosine_similarity(&q, &unrelated);
    assert!(
        sim_rel > sim_unrel + 0.05,
        "expected related ({sim_rel:.3}) >> unrelated ({sim_unrel:.3}) for {}",
        model_dir.display()
    );
}

/// Guard the numeric stability of the embedding output across inference-engine
/// upgrades.
///
/// Persisted memory embeddings are keyed by `model_id`, which stays
/// `all-MiniLM-L6-v2` across a `tract` bump, so `memory.rs`'s
/// model-mismatch check cannot notice a numeric change. If a new tract
/// produced different vectors for the same text, every stored embedding
/// would silently become incomparable with freshly computed ones, and
/// "related still beats unrelated" would not detect it.
///
/// These reference values were captured on tract 0.21.10 and reproduced on
/// 0.23.4, where the largest per-component difference was 1e-6 (float32
/// rounding), i.e. a worst-case cosine deviation around 2e-10. The tolerance
/// below is deliberately far tighter than any retrieval threshold, so a real
/// change in model behaviour fails while rounding does not.
///
/// Skipped when the model is not present locally, like the tests above.
#[test]
fn minilm_embedding_is_numerically_stable_across_inference_engines() {
    let dir = jcode_env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".jcode/models/all-MiniLM-L6-v2"))
        .filter(|d| is_model_available(d));
    let Some(dir) = dir else {
        eprintln!("skip: MiniLM model not present locally");
        return;
    };
    let e = Embedder::load_from_dir(&dir).expect("load model");

    // Captured on tract 0.21.10, first 8 of 384 dimensions.
    let expected: [f32; 8] = [
        0.040730, 0.103227, 0.065710, 0.032524, -0.012075, 0.005709, 0.029490, -0.038528,
    ];
    let got = e
        .embed("how do I set the cargo build profile")
        .expect("embed");

    assert_eq!(got.len(), 384, "MiniLM must stay 384-dimensional");
    let norm: f32 = got.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!(
        (norm - 1.0).abs() < 1e-4,
        "output must stay L2-normalised, got norm {norm}"
    );
    for (i, want) in expected.iter().enumerate() {
        let diff = (got[i] - want).abs();
        assert!(
            diff < 1e-4,
            "dim {i} drifted beyond float32 rounding: expected {want}, got {}, diff {diff:e}",
            got[i]
        );
    }
}

/// Regression test for the input-binding fix: the real MiniLM model must
/// produce meaningfully higher similarity for related vs unrelated text.
/// Skipped automatically if the model isn't present locally.
#[test]
fn minilm_related_beats_unrelated_if_present() {
    let dir = jcode_env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".jcode/models/all-MiniLM-L6-v2"))
        .filter(|d| is_model_available(d));
    match dir {
        Some(d) => related_beats_unrelated(&d),
        None => eprintln!("skip: MiniLM model not present locally"),
    }
}

/// Exploratory check for an alternate model with a DIFFERENT input
/// order/dtype (e5-small-v2: attention_mask declared first). Reports the
/// related vs unrelated gap but does NOT hard-fail: some models need
/// model-specific pooling/normalization (e.g. CLS pooling) that the shared
/// mean-pool path does not yet provide. Skipped if not present locally.
#[test]
fn alt_model_related_beats_unrelated_if_present() {
    let dir = jcode_env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("jcode-memory-bench/models/e5-small-v2"))
        .filter(|d| is_model_available(d));
    let Some(d) = dir else {
        eprintln!("skip: e5-small-v2 model not present locally");
        return;
    };
    let e = Embedder::load_from_dir(&d).expect("load model");
    let q = e.embed("how do I set the cargo build profile").unwrap();
    let related = e.embed("The build uses the selfdev cargo profile").unwrap();
    let unrelated = e.embed("Bees pollinate flowers in spring").unwrap();
    let sim_rel = cosine_similarity(&q, &related);
    let sim_unrel = cosine_similarity(&q, &unrelated);
    eprintln!(
        "e5-small-v2: related={sim_rel:.4} unrelated={sim_unrel:.4} gap={:.4} (informational; mean-pool may need CLS for this family)",
        sim_rel - sim_unrel
    );
}

/// Cross-encoder reranker must score a relevant (query, passage) pair higher
/// than an irrelevant one. Skipped if the model isn't present locally.
#[test]
fn cross_encoder_scores_relevant_higher_if_present() {
    let dir = jcode_env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("jcode-memory-bench/models/ce-minilm-l6"))
        .filter(|d| d.join("model.onnx").exists() && d.join("tokenizer.json").exists());
    let Some(d) = dir else {
        eprintln!("skip: cross-encoder model not present locally");
        return;
    };
    let ce = CrossEncoder::load_from_dir(&d).expect("load cross-encoder");
    let q = "how do I set the cargo build profile";
    let rel = ce
        .score(q, "The build uses the selfdev cargo profile")
        .unwrap();
    let unrel = ce.score(q, "Bees pollinate flowers in spring").unwrap();
    eprintln!("cross-encoder: relevant={rel:.3} irrelevant={unrel:.3}");
    assert!(
        rel > unrel,
        "cross-encoder must score relevant ({rel:.3}) > irrelevant ({unrel:.3})"
    );
}
