// Purpose: Load sentence and cross encoders, generate normalized embeddings and rank similar candidates.
// Invariants: Bind inputs by model role and dtype. Only repair managed artifacts and parse temporary downloads before publishing them.
// Outbound module/file tree:
// crates/jcode-embedding/src/lib.rs
// ├── crates/jcode-embedding/src/tests.rs
// ├── crates/jcode-memory-types/src/ranking.rs
// ├── external: anyhow [runtime]
// ├── external: huggingface.co [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── external: tokenizers [runtime]
// ├── external: tract-hir [runtime]
// └── external: tract-onnx [runtime]
// Inbound consuming file tree:
// crates/jcode-embedding/src/lib.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-embedding/src/tests.rs
// └── crates/jcode-embedding/tests/embed_latency_probe.rs
#![deny(unsafe_code)]
use anyhow::{Context, Result};
use std::path::Path;
use tokenizers::Tokenizer;
use tract_hir::infer::Factoid as _;
use tract_hir::prelude::*;

pub const MODEL_NAME: &str = "all-MiniLM-L6-v2";
// tract 0.23 renamed the runnable plan alias and dropped its third (model)
// type parameter. `into_runnable` now hands back an `Arc<RunnableModel<..>>`.
type RunnableEmbeddingModel = std::sync::Arc<RunnableModel<TypedFact, Box<dyn TypedOp>>>;

const EMBEDDING_DIM: usize = 384;
const MAX_SEQ_LENGTH: usize = 256;

const MODEL_URL: &str =
    "https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/main/onnx/model.onnx";
const TOKENIZER_URL: &str =
    "https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/main/tokenizer.json";

pub type EmbeddingVec = Vec<f32>;

pub struct Embedder {
    model: RunnableEmbeddingModel,
    tokenizer: Tokenizer,
    /// Per-input binding plan: (role, dtype) in the model's DECLARED input order.
    /// Exporters differ in both input ORDER (MiniLM puts input_ids first; e5/bge
    /// put attention_mask first) and DTYPE (f32 vs i64), so we bind by name and
    /// feed each input its model-declared dtype instead of assuming a position.
    input_plan: Vec<(InputRole, DatumType)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum InputRole {
    InputIds,
    AttentionMask,
    TokenTypeIds,
}

fn classify_input(name: &str) -> InputRole {
    let n = name.to_ascii_lowercase();
    if n.contains("attention") || n.contains("mask") {
        InputRole::AttentionMask
    } else if n.contains("token_type") || n.contains("segment") {
        InputRole::TokenTypeIds
    } else {
        InputRole::InputIds
    }
}

impl Embedder {
    /// Explicit directories may contain a different model. Never repair them with MiniLM.
    pub fn load_from_dir(model_dir: &Path) -> Result<Self> {
        Self::load(model_dir, false)
    }

    /// Fetch only missing or malformed artifacts in Jcode's managed MiniLM cache.
    pub fn load_cached(model_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(model_dir)?;
        Self::load(model_dir, true)
    }

    fn load(model_dir: &Path, managed: bool) -> Result<Self> {
        let tokenizer = load_artifact(
            &model_dir.join("tokenizer.json"),
            managed,
            |path| {
                Tokenizer::from_file(path)
                    .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {e}"))
            },
            |file| download(TOKENIZER_URL, file),
        )?;
        let raw = load_artifact(
            &model_dir.join("model.onnx"),
            managed,
            |path| {
                tract_onnx::onnx()
                    .model_for_path(path)
                    .context("Failed to load ONNX model")
            },
            |file| download(MODEL_URL, file),
        )?;

        // Determine each input's role (by name) and dtype (declared, else i64).
        let input_outlets = raw
            .input_outlets()
            .context("Failed to read model input outlets")?
            .to_vec();
        let mut input_plan: Vec<(InputRole, DatumType)> = Vec::with_capacity(input_outlets.len());
        for (ix, outlet) in input_outlets.iter().enumerate() {
            let role = classify_input(&raw.node(outlet.node).name);
            let dt = raw
                .input_fact(ix)
                .ok()
                .and_then(|f| f.datum_type.concretize())
                .unwrap_or(DatumType::I64);
            input_plan.push((role, dt));
        }

        let mut model = raw;
        for (ix, (_, dt)) in input_plan.iter().enumerate() {
            model = model.with_input_fact(ix, InferenceFact::dt_shape(*dt, [1, MAX_SEQ_LENGTH]))?;
        }
        let model = model
            .into_optimized()
            .context("Failed to optimize model")?
            .into_runnable()
            .context("Failed to make model runnable")?;

        Ok(Self {
            model,
            tokenizer,
            input_plan,
        })
    }

    pub fn embed(&self, text: &str) -> Result<EmbeddingVec> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("Tokenization failed: {}", e))?;

        let mut input_ids = vec![0i64; MAX_SEQ_LENGTH];
        let mut attention_mask = vec![0i64; MAX_SEQ_LENGTH];
        let token_type_ids = vec![0i64; MAX_SEQ_LENGTH];

        let ids = encoding.get_ids();
        let len = ids.len().min(MAX_SEQ_LENGTH);

        for i in 0..len {
            input_ids[i] = ids[i] as i64;
            attention_mask[i] = 1;
        }

        // Build each input tensor by role, cast to the model's declared dtype.
        let make = |data: &[i64], dt: DatumType| -> Result<Tensor> {
            let t: Tensor =
                tract_ndarray::Array2::from_shape_vec((1, MAX_SEQ_LENGTH), data.to_vec())?.into();
            Ok(t.cast_to_dt(dt)?.into_owned())
        };

        let mut inputs: TVec<TValue> = tvec![];
        for (role, dt) in &self.input_plan {
            let data: &[i64] = match role {
                InputRole::InputIds => &input_ids,
                InputRole::AttentionMask => &attention_mask,
                InputRole::TokenTypeIds => &token_type_ids,
            };
            inputs.push(make(data, *dt)?.into());
        }

        let outputs = self.model.run(inputs)?;

        let output = outputs[0].to_plain_array_view::<f32>()?.to_owned();

        let shape = output.shape();
        if shape.len() == 3 {
            let seq_len = shape[1];
            let hidden_dim = shape[2];
            let mut embedding = vec![0f32; hidden_dim];

            let valid_tokens = len.min(seq_len);

            for i in 0..valid_tokens {
                for j in 0..hidden_dim {
                    embedding[j] += output[[0, i, j]];
                }
            }

            for val in &mut embedding {
                *val /= valid_tokens.max(1) as f32;
            }

            let norm: f32 = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
            if norm > 0.0 {
                for val in &mut embedding {
                    *val /= norm;
                }
            }

            Ok(embedding)
        } else {
            anyhow::bail!("Unexpected output shape: {:?}", shape);
        }
    }

    pub fn embed_batch(&self, texts: &[&str]) -> Result<Vec<EmbeddingVec>> {
        texts.iter().map(|t| self.embed(t)).collect()
    }
}

/// Build the run() inputs for a BERT-style model from token ids, honoring the
/// model's declared input order/role/dtype. Shared by Embedder and CrossEncoder.
fn build_bert_inputs(
    input_plan: &[(InputRole, DatumType)],
    ids: &[u32],
    type_ids: &[u32],
) -> Result<TVec<TValue>> {
    let mut input_ids = vec![0i64; MAX_SEQ_LENGTH];
    let mut attention_mask = vec![0i64; MAX_SEQ_LENGTH];
    let mut token_type_ids = vec![0i64; MAX_SEQ_LENGTH];
    let len = ids.len().min(MAX_SEQ_LENGTH);
    for i in 0..len {
        input_ids[i] = ids[i] as i64;
        attention_mask[i] = 1;
        if i < type_ids.len() {
            token_type_ids[i] = type_ids[i] as i64;
        }
    }
    let make = |data: &[i64], dt: DatumType| -> Result<Tensor> {
        let t: Tensor =
            tract_ndarray::Array2::from_shape_vec((1, MAX_SEQ_LENGTH), data.to_vec())?.into();
        Ok(t.cast_to_dt(dt)?.into_owned())
    };
    let mut inputs: TVec<TValue> = tvec![];
    for (role, dt) in input_plan {
        let data: &[i64] = match role {
            InputRole::InputIds => &input_ids,
            InputRole::AttentionMask => &attention_mask,
            InputRole::TokenTypeIds => &token_type_ids,
        };
        inputs.push(make(data, *dt)?.into());
    }
    Ok(inputs)
}

/// A cross-encoder reranker: scores a (query, passage) pair jointly and returns
/// a single relevance logit. Used to reorder a candidate set after first-stage
/// retrieval (recall-5). Higher score = more relevant.
pub struct CrossEncoder {
    model: RunnableEmbeddingModel,
    tokenizer: Tokenizer,
    input_plan: Vec<(InputRole, DatumType)>,
}

impl CrossEncoder {
    pub fn load_from_dir(model_dir: &Path) -> Result<Self> {
        let model_path = model_dir.join("model.onnx");
        let tokenizer_path = model_dir.join("tokenizer.json");
        let tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {}", e))?;

        let raw = tract_onnx::onnx()
            .model_for_path(&model_path)
            .context("Failed to load cross-encoder ONNX model")?;
        let input_outlets = raw.input_outlets().context("read input outlets")?.to_vec();
        let mut input_plan: Vec<(InputRole, DatumType)> = Vec::with_capacity(input_outlets.len());
        for (ix, outlet) in input_outlets.iter().enumerate() {
            let role = classify_input(&raw.node(outlet.node).name);
            let dt = raw
                .input_fact(ix)
                .ok()
                .and_then(|f| f.datum_type.concretize())
                .unwrap_or(DatumType::I64);
            input_plan.push((role, dt));
        }
        let mut model = raw;
        for (ix, (_, dt)) in input_plan.iter().enumerate() {
            model = model.with_input_fact(ix, InferenceFact::dt_shape(*dt, [1, MAX_SEQ_LENGTH]))?;
        }
        let model = model
            .into_optimized()
            .context("optimize cross-encoder")?
            .into_runnable()
            .context("make cross-encoder runnable")?;
        Ok(Self {
            model,
            tokenizer,
            input_plan,
        })
    }

    /// Relevance score for a (query, passage) pair. Higher = more relevant.
    pub fn score(&self, query: &str, passage: &str) -> Result<f32> {
        let encoding = self
            .tokenizer
            .encode((query, passage), true)
            .map_err(|e| anyhow::anyhow!("Tokenization failed: {}", e))?;
        let inputs = build_bert_inputs(
            &self.input_plan,
            encoding.get_ids(),
            encoding.get_type_ids(),
        )?;
        let outputs = self.model.run(inputs)?;
        let view = outputs[0].to_plain_array_view::<f32>()?;
        // logits shape is [1, 1] (relevance) or [1, N]; take the first/primary.
        view.iter()
            .next()
            .copied()
            .ok_or_else(|| anyhow::anyhow!("empty cross-encoder output"))
    }

    /// Rerank `(id, text)` candidates by cross-encoder score against `query`.
    /// Returns ids sorted by descending relevance.
    pub fn rerank(
        &self,
        query: &str,
        candidates: &[(String, String)],
    ) -> Result<Vec<(String, f32)>> {
        let mut scored: Vec<(String, f32)> = Vec::with_capacity(candidates.len());
        for (id, text) in candidates {
            let s = self.score(query, text)?;
            scored.push((id.clone(), s));
        }
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(scored)
    }
}

pub const fn embedding_dim() -> usize {
    EMBEDDING_DIM
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }

    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();

    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }

    dot / (norm_a * norm_b)
}

pub fn batch_cosine_similarity(query: &[f32], candidates: &[&[f32]]) -> Vec<f32> {
    let dim = query.len();
    if dim == 0 || candidates.is_empty() {
        return vec![0.0; candidates.len()];
    }

    candidates
        .iter()
        .map(|c| {
            if c.len() != dim {
                0.0
            } else {
                c.iter().zip(query.iter()).map(|(a, b)| a * b).sum()
            }
        })
        .collect()
}

pub fn find_similar(
    query: &[f32],
    candidates: &[EmbeddingVec],
    threshold: f32,
    top_k: usize,
) -> Vec<(usize, f32)> {
    let refs: Vec<&[f32]> = candidates.iter().map(|v| v.as_slice()).collect();
    let scores = batch_cosine_similarity(query, &refs);

    jcode_memory_types::ranking::top_k_by_score(
        scores
            .into_iter()
            .enumerate()
            .filter(|(_, score)| *score >= threshold),
        top_k,
    )
}

pub fn is_model_available(model_dir: &Path) -> bool {
    ["model.onnx", "tokenizer.json"].iter().all(|name| {
        model_dir
            .join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

fn load_artifact<T>(
    path: &Path,
    managed: bool,
    parse: impl Fn(&Path) -> Result<T>,
    fetch: impl FnOnce(&mut std::fs::File) -> Result<()>,
) -> Result<T> {
    if !managed || path.is_symlink() {
        return parse(path);
    }
    let existing = path.try_exists()?;
    if existing {
        anyhow::ensure!(path.is_file(), "Expected a file at {}", path.display());
        std::fs::File::open(path)?;
        if let Ok(value) = parse(path) {
            return Ok(value);
        }
    }

    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing model directory")?)?;
    fetch(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    let value =
        parse(tmp.path()).with_context(|| format!("Invalid download for {}", path.display()))?;
    if existing {
        tmp.persist(path)?;
    } else if let Err(error) = tmp.persist_noclobber(path) {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            return parse(path);
        }
        return Err(error.into());
    }
    Ok(value)
}

fn download(url: &'static str, file: &mut std::fs::File) -> Result<()> {
    // The blocking client cannot run on the caller's async runtime.
    std::thread::scope(|scope| {
        scope
            .spawn(move || -> Result<()> {
                let client = reqwest::blocking::Client::builder()
                    .user_agent(concat!("jcode-embedding/", env!("CARGO_PKG_VERSION")))
                    .timeout(std::time::Duration::from_secs(300))
                    .build()?;
                let mut response = client.get(url).send()?;
                anyhow::ensure!(
                    response.status() == reqwest::StatusCode::OK,
                    "Failed to download {url}: {}",
                    response.status()
                );
                let expected = response.content_length();
                let written = response.copy_to(file)?;
                anyhow::ensure!(
                    written > 0 && expected.is_none_or(|n| n == written),
                    "Incomplete download for {url}"
                );
                Ok(())
            })
            .join()
            .map_err(|_| anyhow::anyhow!("Embedding model download thread panicked"))?
    })
}

#[cfg(test)]
mod tests;
