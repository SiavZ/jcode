// Purpose: Extract ranked files, symbol declarations and region bodies from earlier search reports.
// Invariants: Track each pending range against its file and apply the confidence profile for the observed section.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep/trace.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
use super::args::normalize_context_path;
use super::context::*;
use super::{DateTime, HashMap, HashSet, Path, ToolContext, Utc};

fn parse_structure_items(content: &str) -> Vec<(&'static str, String, usize, usize)> {
    content
        .lines()
        .filter_map(|line| parse_structure_item_line(line.trim()))
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct RegionConfidenceProfile {
    body_confidence: f32,
    current_version_confidence: f32,
    prune_confidence: f32,
    source_strength: &'static str,
}

#[derive(Debug, Clone)]
struct PendingTraceRegion {
    path: String,
    kind: Option<&'static str>,
    start_line: usize,
    end_line: usize,
}

pub(super) fn collect_outline_symbols(
    content: &str,
    path: &str,
    context: &mut AgentGrepHarnessContext,
    exposure: ExposureDescriptor,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    for (kind, label, _start_line, _end_line) in parse_structure_items(content) {
        let symbol = tune_known_symbol(
            AgentGrepKnownSymbol {
                path: path.to_string(),
                symbol: label,
                kind: Some(kind),
                structure_confidence: 0.92,
                body_confidence: 0.1,
                current_version_confidence: 0.82,
                prune_confidence: 0.8,
                source_strength: "outline_only",
                reasons: vec!["agentgrep_outline_structure"],
            },
            exposure,
            search_root,
            ctx,
            file_mtime_cache,
        );
        push_known_symbol(context, symbol);
    }
}

pub(super) fn collect_trace_exposure(
    content: &str,
    search_root: &Path,
    ctx: &ToolContext,
    context: &mut AgentGrepHarnessContext,
    focus: &mut HashSet<String>,
    exposure: ExposureDescriptor,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    let mut current_file: Option<String> = None;
    let mut section: Option<&str> = None;
    let mut pending_region: Option<PendingTraceRegion> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(path) = parse_ranked_file_header(trimmed) {
            current_file = Some(path.clone());
            focus.insert(path.clone());
            let known = tune_known_file(
                AgentGrepKnownFile {
                    path,
                    structure_confidence: 0.72,
                    body_confidence: 0.2,
                    current_version_confidence: 0.78,
                    prune_confidence: 0.62,
                    source_strength: "trace_summary",
                    reasons: vec!["agentgrep_trace_file"],
                },
                exposure,
                search_root,
                ctx,
                file_mtime_cache,
            );
            push_known_file(context, known);
            section = None;
            pending_region = None;
            continue;
        }
        if let Some(best_file) = trimmed.strip_prefix("best answer likely in ") {
            if let Some(path) = normalize_context_path(best_file.trim(), search_root, ctx) {
                focus.insert(path);
            }
            continue;
        }
        match trimmed {
            "structure:" => {
                section = Some("structure");
                pending_region = None;
                continue;
            }
            "regions:" => {
                section = Some("regions");
                pending_region = None;
                continue;
            }
            _ => {}
        }

        let Some(file_path) = current_file.clone() else {
            continue;
        };

        if section == Some("structure") {
            if let Some((kind, label, _start_line, _end_line)) = parse_structure_item_line(trimmed)
            {
                let symbol = tune_known_symbol(
                    AgentGrepKnownSymbol {
                        path: file_path,
                        symbol: label,
                        kind: Some(kind),
                        structure_confidence: 0.82,
                        body_confidence: 0.12,
                        current_version_confidence: 0.78,
                        prune_confidence: 0.66,
                        source_strength: "trace_structure",
                        reasons: vec!["agentgrep_trace_structure"],
                    },
                    exposure,
                    search_root,
                    ctx,
                    file_mtime_cache,
                );
                push_known_symbol(context, symbol);
            }
            continue;
        }

        if section == Some("regions") {
            if let Some((label, start_line, end_line)) = parse_region_header_line(trimmed) {
                pending_region = Some(PendingTraceRegion {
                    path: file_path.clone(),
                    kind: None,
                    start_line,
                    end_line,
                });
                let symbol = tune_known_symbol(
                    AgentGrepKnownSymbol {
                        path: file_path,
                        symbol: label,
                        kind: None,
                        structure_confidence: 0.86,
                        body_confidence: 0.28,
                        current_version_confidence: 0.8,
                        prune_confidence: 0.68,
                        source_strength: "trace_region",
                        reasons: vec!["agentgrep_trace_region_header"],
                    },
                    exposure,
                    search_root,
                    ctx,
                    file_mtime_cache,
                );
                push_known_symbol(context, symbol);
                continue;
            }
            if let Some(kind) = trimmed.strip_prefix("kind: ") {
                if let Some(region) = pending_region.as_mut() {
                    region.kind = Some(leak_str(kind.trim().to_string()));
                }
                continue;
            }
            if (trimmed == "full region:" || trimmed == "snippet:")
                && let Some(region) = pending_region.take()
            {
                let profile = if trimmed == "full region:" {
                    RegionConfidenceProfile {
                        body_confidence: 0.9,
                        current_version_confidence: 0.72,
                        prune_confidence: 0.82,
                        source_strength: "full_region",
                    }
                } else {
                    RegionConfidenceProfile {
                        body_confidence: 0.48,
                        current_version_confidence: 0.72,
                        prune_confidence: 0.52,
                        source_strength: "snippet",
                    }
                };
                let region = tune_known_region(
                    AgentGrepKnownRegion {
                        path: region.path,
                        start_line: region.start_line,
                        end_line: region.end_line,
                        body_confidence: profile.body_confidence,
                        current_version_confidence: profile.current_version_confidence,
                        prune_confidence: profile.prune_confidence,
                        source_strength: profile.source_strength,
                        reasons: vec!["agentgrep_trace_region_body"],
                    },
                    exposure,
                    search_root,
                    ctx,
                    file_mtime_cache,
                );
                push_known_region(context, region);
            }
        }
    }
}
