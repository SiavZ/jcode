// Purpose: Label the candidate pool with a model and read the labels.
// Invariants: Labels are cached in the benchmark directory.
// Outbound module/file tree:
// src/bin/memory_recall_bench/judge.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/bin/memory_recall_bench.rs
// └── src/bin/memory_recall_bench/candidate_pool.rs
use super::candidate_pool::PoolCandidate;
use super::{bench_root, parse_kv};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ---------------- LLM judge (direct Anthropic via jcode Sidecar) ----------------

#[derive(Deserialize)]
struct JudgeInput {
    qid: String,
    query: String,
    candidates: Vec<PoolCandidate>,
}

pub(super) const JUDGE_SYSTEM: &str = "You judge whether stored MEMORIES would be genuinely useful to surface to an AI coding agent given the CURRENT conversation context. \
Be strict and prefer precision: a memory is relevant ONLY if a competent engineer would say \"yes, knowing this specifically helps respond here.\" \
Mark relevant when the memory is a fact, user preference, correction, or procedure that applies to what is happening right now. \
Mark NOT relevant when it is off-topic, generic/obvious, only shares surface keywords, or would be noise. When unsure, exclude it. \
The context contains boilerplate (system reminders, tool output); focus on what is actually being worked on. \
Reply with ONLY a JSON array of the relevant candidate numbers, e.g. [1,4] or []. No prose.";

fn build_judge_prompt(input: &JudgeInput) -> String {
    let query = truncate_for_judge(&input.query, 6000);
    let mut p = String::new();
    p.push_str("CURRENT CONTEXT:\n");
    p.push_str(&query);
    p.push_str("\n\nCANDIDATE MEMORIES:\n");
    for (i, c) in input.candidates.iter().enumerate() {
        p.push_str(&format!("{}. {}\n", i + 1, c.content.replace('\n', " ")));
    }
    p.push_str("\nReturn the numbers of the relevant memories as a JSON array.");
    p
}

fn truncate_for_judge(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    // Keep the TAIL: the most recent context is the most informative for recall.
    let chars: Vec<char> = s.chars().collect();
    chars[chars.len() - max..].iter().collect()
}

fn parse_judge_response(resp: &str, n: usize) -> Vec<usize> {
    // Extract the first JSON array of integers from the response.
    let start = resp.find('[');
    let end = resp.rfind(']');
    let (Some(s), Some(e)) = (start, end) else {
        return Vec::new();
    };
    if e < s {
        return Vec::new();
    }
    let slice = &resp[s..=e];
    let nums: Vec<i64> = serde_json::from_str(slice).unwrap_or_default();
    nums.into_iter()
        .filter_map(|x| {
            let idx = x as usize;
            if idx >= 1 && idx <= n {
                Some(idx - 1)
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn cmd_judge(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let model = opts
        .get("model")
        .cloned()
        .unwrap_or_else(|| "claude-sonnet-4-5-20250929".to_string());
    let concurrency: usize = opts
        .get("concurrency")
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    // Backend: explicit --backend, else infer from model name.
    let backend = opts.get("backend").cloned().unwrap_or_else(|| {
        if model.starts_with("gpt") || model.starts_with("o1") || model.starts_with("o3") {
            "openai".to_string()
        } else {
            "claude".to_string()
        }
    });
    // Reasoning effort override (OpenAI only); default "none" for no-thinking.
    let reasoning = opts
        .get("reasoning")
        .cloned()
        .unwrap_or_else(|| "none".to_string());

    let input_path = bench_root().join("labels/judge_ready.jsonl");
    let text = std::fs::read_to_string(&input_path)
        .with_context(|| format!("reading {}", input_path.display()))?;
    let inputs: Vec<JudgeInput> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    eprintln!(
        "Judging {} queries with model {} backend={} (concurrency {})",
        inputs.len(),
        model,
        backend,
        concurrency
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let queries = inputs.len();
    let results = rt.block_on(async {
        use futures::stream::{self, StreamExt};
        stream::iter(inputs)
            .map(|input| {
                let model = model.clone();
                let backend = backend.clone();
                let reasoning = reasoning.clone();
                async move {
                    let sidecar = if backend == "openai" {
                        let eff = if reasoning == "default" {
                            None
                        } else {
                            Some(reasoning)
                        };
                        jcode::sidecar::Sidecar::with_openai_model(&model, eff)
                    } else {
                        jcode::sidecar::Sidecar::with_claude_model(&model)
                    };
                    let prompt = build_judge_prompt(&input);
                    let n = input.candidates.len();
                    // Stays None when both calls fail: the query is then unjudged,
                    // which is not the same as "nothing relevant".
                    let mut relevant_ids: Option<Vec<String>> = None;
                    // Retry once on transient failure.
                    for attempt in 0..2 {
                        match sidecar.complete(JUDGE_SYSTEM, &prompt).await {
                            Ok(resp) => {
                                let idxs = parse_judge_response(&resp, n);
                                relevant_ids = Some(
                                    idxs.into_iter()
                                        .map(|i| input.candidates[i].id.clone())
                                        .collect(),
                                );
                                break;
                            }
                            Err(e) => {
                                if attempt == 1 {
                                    eprintln!("judge failed for {}: {}", input.qid, e);
                                } else {
                                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                                }
                            }
                        }
                    }
                    relevant_ids.map(|relevant_ids| GoldRecord {
                        qid: input.qid,
                        relevant_ids,
                    })
                }
            })
            .buffer_unordered(concurrency)
            .filter_map(futures::future::ready)
            .collect::<Vec<_>>()
            .await
    });

    let out_path = bench_root().join("labels/gold.jsonl");
    anyhow::ensure!(
        !results.is_empty(),
        "no query was judged; {} was not changed",
        out_path.display()
    );
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = String::new();
    let mut with_rel = 0usize;
    let mut total = 0usize;
    for g in &results {
        if !g.relevant_ids.is_empty() {
            with_rel += 1;
        }
        total += g.relevant_ids.len();
        out.push_str(&serde_json::to_string(g)?);
        out.push('\n');
    }
    std::fs::write(&out_path, out)?;
    println!(
        "Judged {} of {} queries -> {} ({} with >=1 relevant, {} total labels)",
        results.len(),
        queries,
        out_path.display(),
        with_rel,
        total
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct GoldRecord {
    qid: String,
    relevant_ids: Vec<String>,
}

pub(super) fn read_gold() -> Result<HashMap<String, Vec<String>>> {
    let path = bench_root().join("labels/gold.jsonl");
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {} (run judge first)", path.display()))?;
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Ok(g) = serde_json::from_str::<GoldRecord>(line) {
            map.insert(g.qid, g.relevant_ids);
        }
    }
    Ok(map)
}
