// Purpose: Compare known issue targets with covered and incomplete provider and model pairs.
// Invariants: Match exact models when specified and distinguish missing evidence from partial or complete coverage.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/issues.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/issues.rs
// ├── crates/jcode-base/src/live_tests.rs
// └── crates/jcode-base/src/live_tests/strict.rs
use super::{IssueDrivenLiveProviderTargetSummary, LiveProviderModelCoveragePair};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IssueDrivenLiveProviderTarget {
    provider_id: &'static str,
    provider_label: &'static str,
    model: Option<&'static str>,
    reason: &'static str,
    issue_refs: &'static [&'static str],
}

const ISSUE_DRIVEN_LIVE_PROVIDER_TARGETS: &[IssueDrivenLiveProviderTarget] = &[
    IssueDrivenLiveProviderTarget {
        provider_id: "opencode-go",
        provider_label: "OpenCode Go",
        model: Some("kimi-k2.5"),
        reason: "OpenCode Go auth/server bootstrap regression and post-auth model routing",
        issue_refs: &["#234"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "nvidia-nim",
        provider_label: "NVIDIA NIM",
        model: Some("nvidia/llama-3.1-nemotron-ultra-253b-v1"),
        reason: "NVIDIA NIM provider auth and tool-smoke readiness",
        issue_refs: &["#164", "#197"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "ollama",
        provider_label: "Ollama",
        model: None,
        reason: "Ollama local/LAN setup, model catalog, and model switching regressions",
        issue_refs: &["#155", "#157"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "minimax",
        provider_label: "MiniMax",
        model: Some("MiniMax-M2.7"),
        reason: "MiniMax endpoint/key-region selection and live balance/readiness",
        issue_refs: &["#110", "#131", "#189"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "xiaomi-mimo",
        provider_label: "Xiaomi MiMo",
        model: Some("mimo-v2.5"),
        reason: "Xiaomi MiMo provider configuration and live model/tool support",
        issue_refs: &["#223"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "zai",
        provider_label: "Z.AI",
        model: Some("glm-4.5"),
        reason: "Z.AI and Zhipu BigModel regional endpoint compatibility",
        issue_refs: &["#156", "#161", "#177"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "bedrock",
        provider_label: "AWS Bedrock",
        model: None,
        reason: "AWS Bedrock bearer auth plus Application Inference Profile ARN support",
        issue_refs: &["#107", "#192"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "copilot",
        provider_label: "GitHub Copilot",
        model: Some("gpt-5.4"),
        reason: "Copilot GPT 5.4 model support and parameter compatibility",
        issue_refs: &["#190"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "gemini",
        provider_label: "Google Gemini",
        model: Some("gemini-2.5-pro"),
        reason: "Gemini catalog/picker regression and tool-call live readiness",
        issue_refs: &["#111", "#132"],
    },
    IssueDrivenLiveProviderTarget {
        provider_id: "openai-compatible",
        provider_label: "OpenAI-compatible",
        model: None,
        reason: "Generic OpenAI-compatible custom provider setup, default routing, and local endpoint support",
        issue_refs: &["#82", "#100", "#177", "#204"],
    },
];

pub(super) fn issue_driven_target_summaries(
    covered_pairs: &[LiveProviderModelCoveragePair],
    uncovered_pairs: &[LiveProviderModelCoveragePair],
) -> Vec<IssueDrivenLiveProviderTargetSummary> {
    ISSUE_DRIVEN_LIVE_PROVIDER_TARGETS
        .iter()
        .map(|target| issue_driven_target_summary(target, covered_pairs, uncovered_pairs))
        .collect()
}

fn issue_driven_target_summary(
    target: &IssueDrivenLiveProviderTarget,
    covered_pairs: &[LiveProviderModelCoveragePair],
    uncovered_pairs: &[LiveProviderModelCoveragePair],
) -> IssueDrivenLiveProviderTargetSummary {
    let matches_target = |pair: &LiveProviderModelCoveragePair| {
        pair.provider_id == target.provider_id
            && target
                .model
                .map(|model| pair.model == model)
                .unwrap_or(true)
    };

    let mut observed_models = covered_pairs
        .iter()
        .chain(uncovered_pairs.iter())
        .filter(|pair| matches_target(pair))
        .map(|pair| pair.model.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    observed_models.sort();

    let mut covered_models = covered_pairs
        .iter()
        .filter(|pair| matches_target(pair))
        .map(|pair| pair.model.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    covered_models.sort();

    let missing_checkpoints_by_model = uncovered_pairs
        .iter()
        .filter(|pair| matches_target(pair))
        .map(|pair| {
            let mut missing = pair.missing_checkpoints.clone();
            missing.extend(
                pair.non_passing_checkpoints
                    .iter()
                    .map(|(checkpoint, status)| format!("{checkpoint}:{status:?}")),
            );
            (pair.model.clone(), missing)
        })
        .collect::<BTreeMap<_, _>>();

    let status = if !covered_models.is_empty() {
        "strict_covered"
    } else if !observed_models.is_empty() {
        "observed_missing_strict_checkpoints"
    } else {
        "no_model_specific_live_evidence"
    };

    IssueDrivenLiveProviderTargetSummary {
        provider_id: target.provider_id.to_string(),
        provider_label: target.provider_label.to_string(),
        model: target.model.map(ToString::to_string),
        status: status.to_string(),
        reason: target.reason.to_string(),
        issue_refs: target
            .issue_refs
            .iter()
            .map(|issue| (*issue).to_string())
            .collect(),
        observed_models,
        covered_models,
        missing_checkpoints_by_model,
    }
}
