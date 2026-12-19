// Purpose: Parse tool excerpts, merge file and symbol evidence and serialize confidence scores for a search.
// Invariants: Reduce confidence for compacted or changed evidence, merge reasons without duplicates and omit empty vectors.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: regex [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/history.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/trace.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_search_tests.rs
// └── crates/jcode-app-core/src/tool/agentgrep_tests.rs
use super::{DateTime, HashMap, Path, PathBuf, Result, ToolContext, Utc};
use crate::storage;
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;

#[derive(Debug, Serialize, Default)]
pub(super) struct AgentGrepHarnessContext {
    pub(super) version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) known_regions: Vec<AgentGrepKnownRegion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) known_files: Vec<AgentGrepKnownFile>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) known_symbols: Vec<AgentGrepKnownSymbol>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) focus_files: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct AgentGrepKnownRegion {
    pub(super) path: String,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    pub(super) body_confidence: f32,
    pub(super) current_version_confidence: f32,
    pub(super) prune_confidence: f32,
    pub(super) source_strength: &'static str,
    pub(super) reasons: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub(super) struct AgentGrepKnownFile {
    pub(super) path: String,
    pub(super) structure_confidence: f32,
    pub(super) body_confidence: f32,
    pub(super) current_version_confidence: f32,
    pub(super) prune_confidence: f32,
    pub(super) source_strength: &'static str,
    pub(super) reasons: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub(super) struct AgentGrepKnownSymbol {
    pub(super) path: String,
    pub(super) symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<&'static str>,
    pub(super) structure_confidence: f32,
    pub(super) body_confidence: f32,
    pub(super) current_version_confidence: f32,
    pub(super) prune_confidence: f32,
    pub(super) source_strength: &'static str,
    pub(super) reasons: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ExposureDescriptor {
    pub(super) timestamp: Option<DateTime<Utc>>,
    pub(super) message_index: usize,
    pub(super) total_messages: usize,
    pub(super) compaction_cutoff: Option<usize>,
}

pub(super) fn write_context_json(
    context: AgentGrepHarnessContext,
    ctx: &ToolContext,
) -> Result<PathBuf> {
    let mut path = storage::runtime_dir();
    path.push(format!(
        "jcode-agentgrep-context-{}-{}.json",
        ctx.session_id, ctx.tool_call_id
    ));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, serde_json::to_vec(&context)?)?;
    Ok(path)
}

pub(super) fn tune_known_file(
    mut known: AgentGrepKnownFile,
    exposure: ExposureDescriptor,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) -> AgentGrepKnownFile {
    apply_exposure_tuning(
        Some(&mut known.structure_confidence),
        &mut known.body_confidence,
        &mut known.current_version_confidence,
        &mut known.prune_confidence,
        &mut known.reasons,
        &known.path,
        exposure,
        search_root,
        ctx,
        file_mtime_cache,
    );
    known
}

pub(super) fn tune_known_region(
    mut known: AgentGrepKnownRegion,
    exposure: ExposureDescriptor,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) -> AgentGrepKnownRegion {
    apply_exposure_tuning(
        None,
        &mut known.body_confidence,
        &mut known.current_version_confidence,
        &mut known.prune_confidence,
        &mut known.reasons,
        &known.path,
        exposure,
        search_root,
        ctx,
        file_mtime_cache,
    );
    known
}

pub(super) fn tune_known_symbol(
    mut known: AgentGrepKnownSymbol,
    exposure: ExposureDescriptor,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) -> AgentGrepKnownSymbol {
    apply_exposure_tuning(
        Some(&mut known.structure_confidence),
        &mut known.body_confidence,
        &mut known.current_version_confidence,
        &mut known.prune_confidence,
        &mut known.reasons,
        &known.path,
        exposure,
        search_root,
        ctx,
        file_mtime_cache,
    );
    known
}

#[expect(
    clippy::too_many_arguments,
    reason = "exposure tuning uses several confidence outputs plus exposure metadata and file freshness cache"
)]
fn apply_exposure_tuning(
    structure_confidence: Option<&mut f32>,
    body_confidence: &mut f32,
    current_version_confidence: &mut f32,
    prune_confidence: &mut f32,
    reasons: &mut Vec<&'static str>,
    path: &str,
    exposure: ExposureDescriptor,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    let position_ratio = if exposure.total_messages <= 1 {
        1.0
    } else {
        (exposure.message_index + 1) as f32 / exposure.total_messages as f32
    };
    let memory_multiplier = if exposure
        .compaction_cutoff
        .is_some_and(|cutoff| exposure.message_index < cutoff)
    {
        merge_reasons(reasons, vec!["compacted_history"]);
        0.42
    } else if position_ratio >= 0.85 {
        merge_reasons(reasons, vec!["active_context_tail"]);
        1.0
    } else if position_ratio >= 0.6 {
        merge_reasons(reasons, vec!["recent_context"]);
        0.88
    } else {
        merge_reasons(reasons, vec!["older_context"]);
        0.72
    };

    if let Some(structure_confidence) = structure_confidence {
        *structure_confidence =
            (*structure_confidence * (0.75 + 0.25 * memory_multiplier)).clamp(0.0, 1.0);
    }
    *body_confidence = (*body_confidence * memory_multiplier).clamp(0.0, 1.0);
    *prune_confidence = (*prune_confidence * memory_multiplier).clamp(0.0, 1.0);

    let freshness_multiplier =
        file_freshness_multiplier(path, exposure.timestamp, search_root, ctx, file_mtime_cache);
    if freshness_multiplier < 0.999 {
        merge_reasons(reasons, vec!["file_changed_since_seen"]);
    } else if exposure.timestamp.is_some() {
        merge_reasons(reasons, vec!["file_unchanged_since_seen"]);
    }
    *current_version_confidence =
        (*current_version_confidence * freshness_multiplier).clamp(0.0, 1.0);
}

fn file_freshness_multiplier(
    path: &str,
    exposure_time: Option<DateTime<Utc>>,
    search_root: &Path,
    ctx: &ToolContext,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) -> f32 {
    let Some(exposure_time) = exposure_time else {
        return 0.7;
    };

    let modified_at = file_mtime_cache
        .entry(path.to_string())
        .or_insert_with(|| file_modified_at(path, search_root, ctx))
        .to_owned();
    let Some(modified_at) = modified_at else {
        return 0.72;
    };
    if modified_at <= exposure_time {
        return 1.0;
    }

    let delta = modified_at.signed_duration_since(exposure_time);
    if delta.num_seconds() <= 5 {
        0.92
    } else if delta.num_minutes() <= 10 {
        0.68
    } else if delta.num_hours() <= 6 {
        0.45
    } else {
        0.25
    }
}

fn file_modified_at(path: &str, search_root: &Path, ctx: &ToolContext) -> Option<DateTime<Utc>> {
    let candidate = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        let resolved = ctx.resolve_path(Path::new(path));
        if resolved.starts_with(search_root) {
            resolved
        } else {
            search_root.join(path)
        }
    };
    let modified = std::fs::metadata(candidate).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(modified))
}

pub(super) fn push_known_file(context: &mut AgentGrepHarnessContext, known: AgentGrepKnownFile) {
    if let Some(existing) = context
        .known_files
        .iter_mut()
        .find(|entry| entry.path == known.path)
    {
        existing.structure_confidence = existing
            .structure_confidence
            .max(known.structure_confidence);
        existing.body_confidence = existing.body_confidence.max(known.body_confidence);
        existing.current_version_confidence = existing
            .current_version_confidence
            .max(known.current_version_confidence);
        existing.prune_confidence = existing.prune_confidence.max(known.prune_confidence);
        merge_reasons(&mut existing.reasons, known.reasons);
        return;
    }
    context.known_files.push(known);
}

pub(super) fn push_known_region(
    context: &mut AgentGrepHarnessContext,
    known: AgentGrepKnownRegion,
) {
    if let Some(existing) = context.known_regions.iter_mut().find(|entry| {
        entry.path == known.path
            && entry.start_line == known.start_line
            && entry.end_line == known.end_line
    }) {
        existing.body_confidence = existing.body_confidence.max(known.body_confidence);
        existing.current_version_confidence = existing
            .current_version_confidence
            .max(known.current_version_confidence);
        existing.prune_confidence = existing.prune_confidence.max(known.prune_confidence);
        merge_reasons(&mut existing.reasons, known.reasons);
        return;
    }
    context.known_regions.push(known);
}

pub(super) fn push_known_symbol(
    context: &mut AgentGrepHarnessContext,
    known: AgentGrepKnownSymbol,
) {
    if let Some(existing) = context.known_symbols.iter_mut().find(|entry| {
        entry.path == known.path && entry.symbol == known.symbol && entry.kind == known.kind
    }) {
        existing.structure_confidence = existing
            .structure_confidence
            .max(known.structure_confidence);
        existing.body_confidence = existing.body_confidence.max(known.body_confidence);
        existing.current_version_confidence = existing
            .current_version_confidence
            .max(known.current_version_confidence);
        existing.prune_confidence = existing.prune_confidence.max(known.prune_confidence);
        merge_reasons(&mut existing.reasons, known.reasons);
        return;
    }
    context.known_symbols.push(known);
}

fn merge_reasons(existing: &mut Vec<&'static str>, new_reasons: Vec<&'static str>) {
    for reason in new_reasons {
        if !existing.contains(&reason) {
            existing.push(reason);
        }
    }
}

pub(super) fn parse_structure_item_line(
    line: &str,
) -> Option<(&'static str, String, usize, usize)> {
    static STRUCTURE_ITEM_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let captures = STRUCTURE_ITEM_RE
        .get_or_init(|| Regex::new(r"^-\s+([A-Za-z0-9_-]+)\s+(.+?)\s+@\s*(\d+)-(\d+)").ok())
        .as_ref()?
        .captures(line)?;
    let kind = captures.get(1)?.as_str();
    let label = captures.get(2)?.as_str().trim().to_string();
    let start_line = captures.get(3)?.as_str().parse().ok()?;
    let end_line = captures.get(4)?.as_str().parse().ok()?;
    Some((leak_str(kind.to_string()), label, start_line, end_line))
}

pub(super) fn parse_ranked_file_header(line: &str) -> Option<String> {
    static FILE_HEADER_RE: OnceLock<Option<Regex>> = OnceLock::new();
    FILE_HEADER_RE
        .get_or_init(|| Regex::new(r"^\d+\.\s+(.+)$").ok())
        .as_ref()?
        .captures(line)
        .and_then(|captures| {
            captures
                .get(1)
                .map(|value| value.as_str().trim().to_string())
        })
}

pub(super) fn parse_region_header_line(line: &str) -> Option<(String, usize, usize)> {
    static REGION_HEADER_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let captures = REGION_HEADER_RE
        .get_or_init(|| Regex::new(r"^-\s+(.+?)\s+@\s*(\d+)-(\d+)").ok())
        .as_ref()?
        .captures(line)?;
    let label = captures.get(1)?.as_str().trim().to_string();
    let start_line = captures.get(2)?.as_str().parse().ok()?;
    let end_line = captures.get(3)?.as_str().parse().ok()?;
    Some((label, start_line, end_line))
}

pub(super) fn parse_sed_file_range(command: &str) -> Option<(String, usize, usize)> {
    static SED_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let captures = SED_RE
        .get_or_init(|| {
            Regex::new(r#"sed\s+-n\s+['"]?(\d+),(\d+)p['"]?\s+(?:"([^"]+)"|'([^']+)'|([^\s|;]+))"#)
                .ok()
        })
        .as_ref()?
        .captures(command)?;
    let start_line = captures.get(1)?.as_str().parse().ok()?;
    let end_line = captures.get(2)?.as_str().parse().ok()?;
    let path = captures
        .get(3)
        .or_else(|| captures.get(4))
        .or_else(|| captures.get(5))?
        .as_str()
        .to_string();
    Some((path, start_line, end_line))
}

pub(super) fn parse_cat_files(command: &str) -> Vec<String> {
    static CAT_RE: OnceLock<Option<Regex>> = OnceLock::new();
    CAT_RE
        .get_or_init(|| {
            Regex::new(r#"(?:^|[;&|]\s*)cat\s+(?:"([^"]+)"|'([^']+)'|([^\s|;]+))"#).ok()
        })
        .as_ref()
        .map(|regex| {
            regex
                .captures_iter(command)
                .filter_map(|captures| {
                    captures
                        .get(1)
                        .or_else(|| captures.get(2))
                        .or_else(|| captures.get(3))
                        .map(|value| value.as_str().to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_git_show_files(command: &str) -> Vec<String> {
    static GIT_SHOW_RE: OnceLock<Option<Regex>> = OnceLock::new();
    GIT_SHOW_RE
        .get_or_init(|| {
            Regex::new(r#"git\s+show\s+[^:\s]+:(?:"([^"]+)"|'([^']+)'|([^\s|;]+))"#).ok()
        })
        .as_ref()
        .map(|regex| {
            regex
                .captures_iter(command)
                .filter_map(|captures| {
                    captures
                        .get(1)
                        .or_else(|| captures.get(2))
                        .or_else(|| captures.get(3))
                        .map(|value| value.as_str().to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_git_diff_files(command: &str) -> Vec<String> {
    static GIT_DIFF_RE: OnceLock<Option<Regex>> = OnceLock::new();
    GIT_DIFF_RE
        .get_or_init(|| {
            Regex::new(r#"git\s+diff(?:\s+[^\n]*)?\s+--\s+(?:"([^"]+)"|'([^']+)'|([^\s|;]+))"#).ok()
        })
        .as_ref()
        .map(|regex| {
            regex
                .captures_iter(command)
                .filter_map(|captures| {
                    captures
                        .get(1)
                        .or_else(|| captures.get(2))
                        .or_else(|| captures.get(3))
                        .map(|value| value.as_str().to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_path_line_hits(content: &str) -> Vec<(String, usize)> {
    static PATH_LINE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    PATH_LINE_RE
        .get_or_init(|| Regex::new(r"(?m)^([^:\n]+):(\d+):").ok())
        .as_ref()
        .map(|regex| {
            regex
                .captures_iter(content)
                .filter_map(|captures| {
                    let path = captures.get(1)?.as_str().trim().to_string();
                    let line_number = captures.get(2)?.as_str().parse().ok()?;
                    Some((path, line_number))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn leak_str(value: String) -> &'static str {
    Box::leak(value.into_boxed_str())
}
