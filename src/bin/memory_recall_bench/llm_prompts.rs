// Purpose: Hold the benchmark-only prompts and parse their answers.
// Invariants: An index outside the candidate list is ignored.
// Outbound module/file tree:
// src/bin/memory_recall_bench/llm_prompts.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
/// STRICT precision variant of the listwise rerank system prompt. Pushes the
/// model to keep ONLY memories it is near-certain are useful for THIS request,
/// and to prefer an empty result over any marginal/keyword-only match. This is
/// the precision lever: the default prompt keeps "clearly useful" items, this one
/// keeps "you would bet the memory is needed to answer well".
pub(super) const LLM_RERANK_STRICT_SYSTEM: &str = "You decide which stored MEMORIES to surface to an AI coding agent for the CURRENT request. \
Apply a STRICT relevance bar: keep a memory ONLY if a competent engineer, seeing the current request, would clearly want that specific fact/preference/correction/procedure to answer well. \
When in doubt, DROP it. Reject generic, off-topic, stale, or merely keyword-overlapping memories. \
Most requests need 0-2 memories; returning an empty list is correct and expected when nothing clearly applies. \
Never pad to a fixed count. \
Reply with ONLY a JSON array of the kept candidate numbers, best first, e.g. [3,1] (or [] if none qualify). No prose.";

/// Confidence-SCORED rerank: the model assigns each candidate a 0-100 usefulness
/// score for the current request. We cache the full score map, then a cheap
/// threshold sweep picks the dynamic injected set (count varies per query,
/// including 0). Scoring (vs binary keep/drop) gives a calibrated knob to push
/// precision toward 1.0 by raising the threshold, with recall/cost reported.
pub(super) const LLM_SCORED_SYSTEM: &str = "You score how useful each stored MEMORY would be to surface to an AI coding agent for the CURRENT request. \
For each candidate, output an integer 0-100: 100 = clearly essential to answer this request well (a directly-applicable fact/preference/correction/procedure); \
0 = irrelevant, generic, stale, or only shares surface keywords. Use the full range and be calibrated: most candidates in a pool are NOT relevant and should score low. \
Reply with ONLY a JSON object mapping candidate number to score, e.g. {\"1\":5,\"2\":95,\"3\":0}. Include EVERY candidate. No prose.";

// ---- Synthesis ("fork writes what to inject") experiment -----------------
//
// Instead of selecting relevant memories (llm_rerank), the model reads the
// high-recall pool + focused context and SYNTHESIZES a tight injection note,
// citing which memory ids it drew from. Faithfulness is constrained: use ONLY
// the provided memories, invent nothing. We score recall/precision on the cited
// `used` ids (comparable to llm_rerank) and save the notes for quality review.
pub(super) const LLM_SYNTH_SYSTEM: &str = "You prepare a memory context note for an AI coding agent. \
You are given the CURRENT request and a pool of candidate stored MEMORIES (high recall, mixed relevance). \
Write a concise note containing ONLY the facts/preferences/corrections from the candidates that are genuinely useful for the current request. \
STRICT RULES: use ONLY information present in the candidate memories; invent NOTHING; omit anything irrelevant; if nothing is relevant, return an empty note and empty used list. \
Merge related points and drop irrelevant halves of partially-relevant memories. \
Reply with ONLY a JSON object: {\"used\":[candidate numbers you drew from],\"note\":\"the synthesized context, or empty string\"}. No prose outside the JSON.";

pub(super) fn build_synth_prompt(query: &str, candidates: &[(String, String)]) -> String {
    let q = if query.chars().count() > 4000 {
        query
            .chars()
            .skip(query.chars().count() - 4000)
            .collect::<String>()
    } else {
        query.to_string()
    };
    let mut p = String::new();
    p.push_str("CURRENT REQUEST:\n");
    p.push_str(&q);
    p.push_str("\n\nCANDIDATE MEMORIES:\n");
    for (i, (_id, content)) in candidates.iter().enumerate() {
        p.push_str(&format!("{}. {}\n", i + 1, content.replace('\n', " ")));
    }
    p.push_str(
        "\nReturn {\"used\":[...],\"note\":\"...\"} drawing ONLY from the candidates above.",
    );
    p
}

/// Parse the synth JSON, returning (used 0-based indices, note text). Tolerant of
/// surrounding prose by extracting the first {..} object.
pub(super) fn parse_synth_response(resp: &str, n: usize) -> (Vec<usize>, String) {
    let (Some(s), Some(e)) = (resp.find('{'), resp.rfind('}')) else {
        return (Vec::new(), String::new());
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&resp[s..=e]) else {
        return (Vec::new(), String::new());
    };
    let note = v
        .get("note")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let mut seen = std::collections::HashSet::new();
    let used = v
        .get("used")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_i64())
                .filter_map(|x| {
                    let idx = usize::try_from(x).ok()?;
                    if idx >= 1 && idx <= n && seen.insert(idx) {
                        Some(idx - 1)
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    (used, note)
}

/// Parse a `{"1":95,"2":0,...}` score map into `(candidate_index, score)` pairs
/// (0-based index). Tolerates surrounding prose and missing candidates.
pub(super) fn parse_scored_response(resp: &str, n: usize) -> Vec<(usize, f32)> {
    let (Some(s), Some(e)) = (resp.find('{'), resp.rfind('}')) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&resp[s..=e]) else {
        return Vec::new();
    };
    let Some(obj) = v.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (k, val) in obj {
        let Ok(idx1) = k.trim().parse::<usize>() else {
            continue;
        };
        if idx1 < 1 || idx1 > n {
            continue;
        }
        let score = val
            .as_f64()
            .or_else(|| val.as_str().and_then(|s| s.parse().ok()));
        if let Some(sc) = score {
            out.push((idx1 - 1, sc as f32));
        }
    }
    out
}
