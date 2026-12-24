// Purpose: Load the optional embedding and reranker models of a metrics run.
// Invariants: Only the selected configs load a backend. The production manager writes to a temporary home.
// Outbound module/file tree:
// src/bin/memory_recall_bench/embedding_backends.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/embedding_backend.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench/corpus.rs
// └── src/bin/memory_recall_bench/metrics_run.rs
use super::corpus::load_graph;
use super::metrics_run::MetricsRun;
use anyhow::Result;
use std::path::Path;

/// Optional backends that only some configs load.
pub(super) struct Backends {
    pub(super) prod_mgr: Option<jcode::memory::MemoryManager>,
    pub(super) alt_embedder: Option<jcode::embedding::Embedder>,
    pub(super) query_prefix: String,
    pub(super) alt_corpus_emb: Vec<(String, Vec<f32>)>,
    pub(super) openai_backend: Option<jcode::embedding_backend::OpenAiEmbeddingBackend>,
    pub(super) openai_corpus_emb: Vec<(String, Vec<f32>)>,
    pub(super) ce_reranker: Option<jcode::embedding::CrossEncoder>,
}

impl Backends {
    pub(super) fn load(run: &MetricsRun) -> Result<Backends> {
        let config = run.config.as_str();
        // For `prod_hybrid`: seed a temp JCODE_HOME project graph with the corpus and
        // exercise the REAL shipped MemoryManager::find_similar_hybrid end-to-end.
        let prod_mgr = if config == "prod_hybrid" {
            let tmp = std::env::temp_dir().join(format!("memrecall-prod-{}", std::process::id()));
            std::fs::create_dir_all(&tmp)?;
            // SAFETY: single-threaded setup before any embedding work.
            jcode_env::set_var("JCODE_HOME", &tmp);
            let project_dir = "/bench/prod-validate";
            let mgr = jcode::memory::MemoryManager::new().with_project_dir(project_dir);
            let graph = load_graph(Path::new(&run.graph_file))?;
            mgr.save_project_graph(&graph)?;
            Some(mgr)
        } else {
            None
        };

        // Optional alternative embedder for A/B (e.g. bge-small). When set, we
        // re-embed the corpus with this model and embed queries with the query
        // prefix. Used by the *_alt configs.
        let alt_embedder = run.opts.get("embedder").map(|dir| {
            eprintln!("Loading alt embedder from {dir}");
            jcode::embedding::Embedder::load_from_dir(Path::new(dir)).expect("load alt embedder")
        });
        let query_prefix = run.opts.get("query_prefix").cloned().unwrap_or_default();
        let passage_prefix = run.opts.get("passage_prefix").cloned().unwrap_or_default();
        // Precompute alt corpus embeddings (active memories only) once.
        let alt_corpus_emb: Vec<(String, Vec<f32>)> = match alt_embedder.as_ref() {
            Some(emb) => {
                eprintln!(
                    "Re-embedding {} active memories with alt model...",
                    run.corpus.active().count()
                );
                run.corpus
                    .active()
                    .map(|m| {
                        let text = format!("{passage_prefix}{}", m.content);
                        let v = emb.embed(&text).unwrap_or_else(|e| {
                            panic!("alt embedder failed on a memory: {e} (model ONNX output shape likely incompatible with the shared mean-pool path)")
                        });
                        (m.id.clone(), v)
                    })
                    .collect()
            }
            None => Vec::new(),
        };

        // Optional remote OpenAI embedding backend for A/B (configs openai_dense /
        // openai_hybrid). Re-embeds the corpus and queries through the REAL shipped
        // `OpenAiEmbeddingBackend` so the bench measures exactly what production
        // would use. Requires OPENAI_API_KEY (or --openai_key=...). Model/base via
        // --openai_model / --openai_base.
        let openai_backend = if config == "openai_dense" || config == "openai_hybrid" {
            use jcode::embedding_backend::{
                DEFAULT_OPENAI_EMBEDDING_MODEL, OpenAiEmbeddingBackend,
            };
            let model = run
                .opts
                .get("openai_model")
                .cloned()
                .unwrap_or_else(|| DEFAULT_OPENAI_EMBEDDING_MODEL.to_string());
            let key = run
                .opts
                .get("openai_key")
                .cloned()
                .or_else(|| jcode_env::var("OPENAI_API_KEY").ok())
                .or_else(|| {
                    jcode::provider_catalog::load_api_key_from_env_or_config(
                        "OPENAI_API_KEY",
                        "openai.env",
                    )
                })
                .expect("openai_dense/openai_hybrid require OPENAI_API_KEY or --openai_key");
            let base = run.opts.get("openai_base").cloned();
            let dim = run.opts.get("openai_dim").and_then(|s| s.parse().ok());
            eprintln!("Using OpenAI embedding backend model={model}");
            Some(OpenAiEmbeddingBackend::new(model, key, base, dim))
        } else {
            None
        };

        // Precompute OpenAI corpus embeddings (active memories only), batched to
        // amortize HTTP round-trips. id -> vector.
        let openai_corpus_emb: Vec<(String, Vec<f32>)> = match openai_backend.as_ref() {
            Some(b) => {
                use jcode::embedding_backend::EmbeddingBackend;
                let items: Vec<(String, String)> = run
                    .corpus
                    .active()
                    .map(|m| (m.id.clone(), m.content.clone()))
                    .collect();
                eprintln!(
                    "Re-embedding {} active memories with OpenAI backend (batched)...",
                    items.len()
                );
                let mut out: Vec<(String, Vec<f32>)> = Vec::with_capacity(items.len());
                for chunk in items.chunks(128) {
                    let texts: Vec<&str> = chunk.iter().map(|(_, c)| c.as_str()).collect();
                    let vecs = b
                        .embed_passages(&texts)
                        .expect("OpenAI corpus embedding batch failed");
                    for ((id, _), v) in chunk.iter().zip(vecs) {
                        out.push((id.clone(), v));
                    }
                }
                out
            }
            None => Vec::new(),
        };

        // Optional cross-encoder reranker for ce_rerank config.
        let ce_reranker = run.opts.get("reranker").map(|dir| {
            eprintln!("Loading cross-encoder reranker from {dir}");
            jcode::embedding::CrossEncoder::load_from_dir(Path::new(dir)).expect("load reranker")
        });

        Ok(Backends {
            prod_mgr,
            alt_embedder,
            query_prefix,
            alt_corpus_emb,
            openai_backend,
            openai_corpus_emb,
            ce_reranker,
        })
    }
}
