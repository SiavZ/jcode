// Purpose: Pair prior tool calls with results and collect read, shell and search evidence for trace, smart and outline queries.
// Invariants: Skip unavailable sessions and empty contexts, sort focus files and use a per-request modification cache.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep/history.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/trace.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::args::{AgentGrepInput, normalize_context_path, resolve_path_arg};
use super::context::*;
use super::trace::{collect_outline_symbols, collect_trace_exposure};
use super::{DateTime, HashMap, HashSet, Path, PathBuf, Result, ToolContext, Utc, Value};
use crate::message::{ContentBlock, ToolCall};
use crate::session::Session;

#[derive(Debug, Clone)]
struct ToolExposureObservation {
    tool: ToolCall,
    content: String,
    timestamp: Option<DateTime<Utc>>,
    message_index: usize,
}

pub(super) fn maybe_write_context_json(
    params: &AgentGrepInput,
    ctx: &ToolContext,
) -> Result<Option<PathBuf>> {
    if !matches!(params.mode.as_str(), "trace" | "smart" | "outline") {
        return Ok(None);
    }

    let context = build_harness_context(params, ctx);
    let Some(context) = context else {
        return Ok(None);
    };

    write_context_json(context, ctx).map(Some)
}

fn build_harness_context(
    params: &AgentGrepInput,
    ctx: &ToolContext,
) -> Option<AgentGrepHarnessContext> {
    let Ok(session) = Session::load(&ctx.session_id) else {
        return None;
    };
    let observations = collect_tool_exposures(&session);
    let search_root = params
        .path
        .as_deref()
        .map(|path| resolve_path_arg(ctx, path))
        .or_else(|| ctx.working_dir.clone())?;
    let total_messages = session.messages.len().max(1);
    let compaction_cutoff = session
        .compaction
        .as_ref()
        .map(|state| state.covers_up_to_turn.min(total_messages));
    let mut file_mtime_cache = HashMap::new();

    let mut context = AgentGrepHarnessContext {
        version: 1,
        ..Default::default()
    };
    let mut focus = HashSet::new();

    for observation in observations {
        let exposure = ExposureDescriptor {
            timestamp: observation.timestamp,
            message_index: observation.message_index,
            total_messages,
            compaction_cutoff,
        };
        match observation.tool.name.as_str() {
            "read" => collect_read_exposure(
                &observation.tool,
                &search_root,
                ctx,
                &mut context,
                &mut focus,
                exposure,
                &mut file_mtime_cache,
            ),
            "agentgrep" => collect_agentgrep_exposure(
                &observation.tool,
                &observation.content,
                &search_root,
                ctx,
                &mut context,
                &mut focus,
                exposure,
                &mut file_mtime_cache,
            ),
            "bash" => collect_bash_exposure(
                &observation.tool,
                &observation.content,
                &search_root,
                ctx,
                &mut context,
                &mut focus,
                exposure,
                &mut file_mtime_cache,
            ),
            _ => {}
        }
    }

    let mut focus_files = focus.into_iter().collect::<Vec<_>>();
    focus_files.sort();
    context.focus_files = focus_files;
    if context.known_regions.is_empty()
        && context.known_files.is_empty()
        && context.known_symbols.is_empty()
        && context.focus_files.is_empty()
    {
        None
    } else {
        Some(context)
    }
}

fn collect_tool_exposures(session: &Session) -> Vec<ToolExposureObservation> {
    let mut observations = Vec::new();
    let mut tool_map: HashMap<String, ToolCall> = HashMap::new();

    for (message_index, msg) in session.messages.iter().enumerate() {
        for block in &msg.content {
            match block {
                ContentBlock::ToolUse {
                    id, name, input, ..
                } => {
                    tool_map.insert(
                        id.clone(),
                        ToolCall {
                            id: id.clone(),
                            name: name.clone(),
                            input: input.clone(),
                            intent: None,
                            thought_signature: None,
                        },
                    );
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    let tool = tool_map
                        .get(tool_use_id)
                        .cloned()
                        .unwrap_or_else(|| ToolCall {
                            id: tool_use_id.clone(),
                            name: "tool".to_string(),
                            input: Value::Null,
                            intent: None,
                            thought_signature: None,
                        });
                    observations.push(ToolExposureObservation {
                        tool,
                        content: content.clone(),
                        timestamp: msg.timestamp,
                        message_index,
                    });
                }
                _ => {}
            }
        }
    }

    observations
}

fn collect_read_exposure(
    tool: &ToolCall,
    search_root: &Path,
    ctx: &ToolContext,
    context: &mut AgentGrepHarnessContext,
    focus: &mut HashSet<String>,
    exposure: ExposureDescriptor,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    let Some(file_path) = tool.input.get("file_path").and_then(|value| value.as_str()) else {
        return;
    };
    let Some(path) = normalize_context_path(file_path, search_root, ctx) else {
        return;
    };
    let (start_line, end_line) = normalize_read_range_from_tool_input(&tool.input);
    focus.insert(path.clone());
    let region = tune_known_region(
        AgentGrepKnownRegion {
            path: path.clone(),
            start_line,
            end_line,
            body_confidence: 0.85,
            current_version_confidence: 0.88,
            prune_confidence: 0.78,
            source_strength: "full_region",
            reasons: vec!["read_tool_exposure", "session_local_history"],
        },
        exposure,
        search_root,
        ctx,
        file_mtime_cache,
    );
    push_known_region(context, region);
    let file = tune_known_file(
        AgentGrepKnownFile {
            path,
            structure_confidence: 0.55,
            body_confidence: 0.45,
            current_version_confidence: 0.88,
            prune_confidence: 0.4,
            source_strength: "snippet",
            reasons: vec!["read_tool_exposure"],
        },
        exposure,
        search_root,
        ctx,
        file_mtime_cache,
    );
    push_known_file(context, file);
}

#[expect(
    clippy::too_many_arguments,
    reason = "agentgrep exposure collection needs tool payload, content, search root, context, focus set, exposure metadata, and mtime cache"
)]
fn collect_agentgrep_exposure(
    tool: &ToolCall,
    content: &str,
    search_root: &Path,
    ctx: &ToolContext,
    context: &mut AgentGrepHarnessContext,
    focus: &mut HashSet<String>,
    exposure: ExposureDescriptor,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    let Some(mode) = tool.input.get("mode").and_then(|value| value.as_str()) else {
        return;
    };
    match mode {
        "outline" => {
            let file = tool
                .input
                .get("file")
                .and_then(|value| value.as_str())
                .or_else(|| tool.input.get("query").and_then(|value| value.as_str()));
            let Some(file) = file else {
                return;
            };
            let Some(path) = normalize_context_path(file, search_root, ctx) else {
                return;
            };
            focus.insert(path.clone());
            let known = tune_known_file(
                AgentGrepKnownFile {
                    path: path.clone(),
                    structure_confidence: 0.95,
                    body_confidence: 0.15,
                    current_version_confidence: 0.82,
                    prune_confidence: 0.86,
                    source_strength: "outline_only",
                    reasons: vec!["agentgrep_outline_result"],
                },
                exposure,
                search_root,
                ctx,
                file_mtime_cache,
            );
            push_known_file(context, known);
            collect_outline_symbols(
                content,
                &path,
                context,
                exposure,
                search_root,
                ctx,
                file_mtime_cache,
            );
        }
        "trace" | "smart" => {
            if let Some(path_hint) = tool.input.get("path").and_then(|value| value.as_str())
                && let Some(path) = normalize_context_path(path_hint, search_root, ctx)
            {
                focus.insert(path);
            }
            collect_trace_exposure(
                content,
                search_root,
                ctx,
                context,
                focus,
                exposure,
                file_mtime_cache,
            );
        }
        _ => {}
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "bash exposure collection needs tool payload, output content, search root, context, focus set, exposure metadata, and mtime cache"
)]
pub(super) fn collect_bash_exposure(
    tool: &ToolCall,
    content: &str,
    search_root: &Path,
    ctx: &ToolContext,
    context: &mut AgentGrepHarnessContext,
    focus: &mut HashSet<String>,
    exposure: ExposureDescriptor,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    let Some(command) = tool.input.get("command").and_then(|value| value.as_str()) else {
        return;
    };

    if let Some(path) = parse_sed_file_range(command).and_then(|(path, start_line, end_line)| {
        normalize_context_path(&path, search_root, ctx)
            .map(|normalized| (normalized, start_line, end_line))
    }) {
        let (path, start_line, end_line) = path;
        focus.insert(path.clone());
        let region = tune_known_region(
            AgentGrepKnownRegion {
                path,
                start_line,
                end_line,
                body_confidence: 0.78,
                current_version_confidence: 0.7,
                prune_confidence: 0.7,
                source_strength: "snippet",
                reasons: vec!["bash_sed_exposure"],
            },
            exposure,
            search_root,
            ctx,
            file_mtime_cache,
        );
        push_known_region(context, region);
    }

    for candidate in parse_cat_files(command)
        .into_iter()
        .chain(parse_git_show_files(command).into_iter())
        .chain(parse_git_diff_files(command).into_iter())
    {
        let Some(path) = normalize_context_path(&candidate, search_root, ctx) else {
            continue;
        };
        focus.insert(path.clone());
        let known = tune_known_file(
            AgentGrepKnownFile {
                path,
                structure_confidence: 0.5,
                body_confidence: 0.72,
                current_version_confidence: 0.72,
                prune_confidence: 0.55,
                source_strength: "full_file",
                reasons: vec!["bash_file_exposure"],
            },
            exposure,
            search_root,
            ctx,
            file_mtime_cache,
        );
        push_known_file(context, known);
    }

    collect_shell_output_path_exposure(
        content,
        search_root,
        ctx,
        context,
        focus,
        exposure,
        file_mtime_cache,
    );
}

fn normalize_read_range_from_tool_input(input: &Value) -> (usize, usize) {
    if let Some(start_line) = input.get("start_line").and_then(|value| value.as_u64()) {
        let start_line = start_line as usize;
        let end_line = input
            .get("end_line")
            .and_then(|value| value.as_u64())
            .map(|value| value as usize)
            .unwrap_or(
                start_line
                    .saturating_add(
                        input
                            .get("limit")
                            .and_then(|value| value.as_u64())
                            .unwrap_or(200) as usize,
                    )
                    .saturating_sub(1),
            );
        return (start_line.max(1), end_line.max(start_line.max(1)));
    }
    let offset = input
        .get("offset")
        .and_then(|value| value.as_u64())
        .unwrap_or(0) as usize;
    let limit = input
        .get("limit")
        .and_then(|value| value.as_u64())
        .unwrap_or(200) as usize;
    let start_line = offset + 1;
    let end_line = start_line + limit.saturating_sub(1);
    (start_line, end_line)
}

fn collect_shell_output_path_exposure(
    content: &str,
    search_root: &Path,
    ctx: &ToolContext,
    context: &mut AgentGrepHarnessContext,
    focus: &mut HashSet<String>,
    exposure: ExposureDescriptor,
    file_mtime_cache: &mut HashMap<String, Option<DateTime<Utc>>>,
) {
    for (path, line_number) in parse_path_line_hits(content) {
        let Some(path) = normalize_context_path(&path, search_root, ctx) else {
            continue;
        };
        focus.insert(path.clone());
        let file = tune_known_file(
            AgentGrepKnownFile {
                path: path.clone(),
                structure_confidence: 0.28,
                body_confidence: 0.22,
                current_version_confidence: 0.68,
                prune_confidence: 0.18,
                source_strength: "match_line_only",
                reasons: vec!["bash_output_file_hit"],
            },
            exposure,
            search_root,
            ctx,
            file_mtime_cache,
        );
        push_known_file(context, file);
        let region = tune_known_region(
            AgentGrepKnownRegion {
                path,
                start_line: line_number,
                end_line: line_number,
                body_confidence: 0.26,
                current_version_confidence: 0.68,
                prune_confidence: 0.2,
                source_strength: "match_line_only",
                reasons: vec!["bash_output_line_hit"],
            },
            exposure,
            search_root,
            ctx,
            file_mtime_cache,
        );
        push_known_region(context, region);
    }
}
