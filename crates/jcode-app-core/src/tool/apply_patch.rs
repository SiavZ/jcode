// Purpose: Route unified diffs or apply Codex file additions, updates, moves and removals.
// Invariants: Lock all source and destination paths before editing, reject self-moves and account for successful writes even when removal fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/apply_patch.rs
// ├── crates/jcode-app-core/src/tool/apply_patch/hunks.rs
// ├── crates/jcode-app-core/src/tool/apply_patch/report.rs
// ├── crates/jcode-app-core/src/tool/apply_patch_tests.rs
// ├── crates/jcode-app-core/src/tool/config_edit_notice.rs
// ├── crates/jcode-app-core/src/tool/edit_stats.rs
// ├── crates/jcode-app-core/src/tool/file_diff.rs
// ├── crates/jcode-app-core/src/tool/file_lock.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/patch.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-command-risk/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: same_file [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::{Tool, ToolContext, ToolOutput};
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

mod hunks;
mod report;
use hunks::{PatchHunk, apply_update_chunks, is_unified_diff, parse_apply_patch};
#[cfg(test)]
use hunks::{UpdateFileChunk, seek_sequence};
use report::{generate_diff_summary, publish_file_touch};

pub struct ApplyPatchTool;

impl ApplyPatchTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Deserialize)]
struct ApplyPatchInput {
    #[serde(default)]
    intent: Option<String>,
    patch_text: String,
}

fn check_move(source: &Path, destination: &Path) -> Result<()> {
    let same = source == destination
        || (source.try_exists()?
            && destination.try_exists()?
            && same_file::is_same_file(source, destination)?);
    anyhow::ensure!(!same, "Cannot move {} onto itself", source.display());
    Ok(())
}

#[async_trait]
impl Tool for ApplyPatchTool {
    fn name(&self) -> &str {
        "apply_patch"
    }

    fn description(&self) -> &str {
        "Apply a multi-file patch (Codex *** Begin Patch or unified diff)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["patch_text"],
            "properties": {
                "intent": super::intent_schema_property(),
                "patch_text": {
                    "type": "string",
                    "description": "Patch text."
                }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let params: ApplyPatchInput = serde_json::from_value(input)?;
        // `patch` merged into this tool. Plain unified diffs (---/+++) are
        // routed to the unified-diff applier so either format works here.
        if is_unified_diff(&params.patch_text) {
            return super::patch::PatchTool::new()
                .execute(json!({ "patch_text": params.patch_text }), ctx)
                .await;
        }
        let hunks = parse_apply_patch(&params.patch_text)?;

        // A patch can reach config.toml through any hunk kind (add, update,
        // move), so watch the file across the whole invocation rather than
        // threading before/after content through each branch.
        let config_watch = super::config_edit_notice::ConfigEditWatch::begin();

        // Capture whole-file states, including move destinations and AddFile
        // overwrites. Diff the final state so repeated hunks share one coordinate
        // system and failed operations cannot produce a speculative preview.
        let _locks = super::file_lock::lock_all(hunks.iter().flat_map(|hunk| {
            let (path, destination) = match hunk {
                PatchHunk::AddFile { path, .. } | PatchHunk::DeleteFile { path } => (path, None),
                PatchHunk::UpdateFile { path, move_to, .. } => (path, move_to.as_ref()),
            };
            std::iter::once(path)
                .chain(destination)
                .map(|path| ctx.resolve_path(Path::new(path)))
                .collect::<Vec<_>>()
        }))
        .await;
        let mut before = std::collections::BTreeMap::new();
        for hunk in &hunks {
            let (path, destination) = match hunk {
                PatchHunk::AddFile { path, .. } | PatchHunk::DeleteFile { path } => (path, None),
                PatchHunk::UpdateFile { path, move_to, .. } => (path, move_to.as_ref()),
            };
            if let Some(dest) = destination {
                check_move(
                    &ctx.resolve_path(Path::new(path)),
                    &ctx.resolve_path(Path::new(dest)),
                )?;
            }
            for path in std::iter::once(path).chain(destination) {
                if !before.contains_key(path) {
                    let resolved = ctx.resolve_path(Path::new(path));
                    before.insert(path.clone(), super::file_diff::snapshot(&resolved).await);
                }
            }
        }

        let mut results = Vec::new();
        let mut touched_paths = Vec::new();

        for hunk in &hunks {
            match hunk {
                PatchHunk::AddFile { path, contents } => {
                    let resolved = ctx.resolve_path(Path::new(path));
                    if let Some(parent) = resolved.parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    let existed = resolved.exists();
                    let old = tokio::fs::read_to_string(&resolved).await.ok();
                    crate::file_history::tracked_write(
                        &ctx.session_id,
                        &resolved,
                        contents.as_bytes(),
                    )
                    .await?;
                    super::edit_stats::record(
                        &ctx,
                        old.as_deref().unwrap_or(""),
                        contents,
                        existed && old.is_none(),
                    )
                    .await;
                    let diff = generate_diff_summary("", contents);
                    publish_file_touch(
                        &ctx,
                        &resolved,
                        path,
                        "created",
                        &diff,
                        super::edit_stats::line_delta(old.as_deref().unwrap_or(""), contents),
                        params.intent.as_deref(),
                    );
                    touched_paths.push(path.clone());
                    if diff.is_empty() {
                        results.push(format!("✓ {}: created", path));
                    } else {
                        results.push(format!("✓ {}: created\n{}", path, diff));
                    }
                }
                PatchHunk::DeleteFile { path } => {
                    let resolved = ctx.resolve_path(Path::new(path));
                    // `resolve_path` passes absolute paths through unchanged, so
                    // a patch can name any file on disk. The bash gate does not
                    // cover this path, so apply the same absolute deny here
                    // (#604). Only the catastrophic tier: ordinary file deletes
                    // are this tool's normal job.
                    let risk_ctx =
                        jcode_command_risk::RiskContext::from_env(ctx.working_dir.clone());
                    if jcode_command_risk::is_catastrophic_target(&resolved, &risk_ctx) {
                        results.push(format!(
                            "✗ {}: refused, this path is protected and must never \
                             be deleted by an agent",
                            path
                        ));
                        continue;
                    }
                    let old = tokio::fs::read_to_string(&resolved).await.ok();
                    let old_contents = old.as_deref().unwrap_or("");
                    if crate::file_history::tracked_remove(&ctx.session_id, &resolved)
                        .await
                        .is_ok()
                    {
                        super::edit_stats::record(&ctx, old_contents, "", old.is_none()).await;
                        let diff = generate_diff_summary(old_contents, "");
                        publish_file_touch(
                            &ctx,
                            &resolved,
                            path,
                            "deleted",
                            &diff,
                            super::edit_stats::line_delta(old_contents, ""),
                            params.intent.as_deref(),
                        );
                        touched_paths.push(path.clone());
                        if diff.is_empty() {
                            results.push(format!("✓ {}: deleted", path));
                        } else {
                            results.push(format!("✓ {}: deleted\n{}", path, diff));
                        }
                    } else {
                        results.push(format!("✗ {}: failed to delete", path));
                    }
                }
                PatchHunk::UpdateFile {
                    path,
                    move_to,
                    chunks,
                } => {
                    let resolved = ctx.resolve_path(Path::new(path));
                    match apply_update_chunks(&resolved, chunks).await {
                        Ok((old_contents, new_contents)) => {
                            let diff = generate_diff_summary(&old_contents, &new_contents);
                            let delta = super::edit_stats::line_delta(&old_contents, &new_contents);
                            if let Some(dest) = move_to {
                                let dest_resolved = ctx.resolve_path(Path::new(dest));
                                if let Some(parent) = dest_resolved.parent() {
                                    tokio::fs::create_dir_all(parent).await?;
                                }
                                // Earlier hunks or newly created parent directories can resolve aliases.
                                check_move(&resolved, &dest_resolved)?;
                                let dest_existed = dest_resolved.exists();
                                let dest_old = tokio::fs::read_to_string(&dest_resolved).await.ok();
                                crate::file_history::tracked_write(
                                    &ctx.session_id,
                                    &dest_resolved,
                                    new_contents.as_bytes(),
                                )
                                .await?;
                                if let Err(error) =
                                    crate::file_history::tracked_remove(&ctx.session_id, &resolved)
                                        .await
                                {
                                    super::edit_stats::record(
                                        &ctx,
                                        dest_old.as_deref().unwrap_or(""),
                                        &new_contents,
                                        dest_existed && dest_old.is_none(),
                                    )
                                    .await;
                                    return Err(error.context(format!(
                                        "Wrote {dest} but failed to remove {path}"
                                    )));
                                }
                                super::edit_stats::record(
                                    &ctx,
                                    &old_contents,
                                    &new_contents,
                                    false,
                                )
                                .await;
                                if dest_existed {
                                    super::edit_stats::record(
                                        &ctx,
                                        dest_old.as_deref().unwrap_or(""),
                                        "",
                                        dest_old.is_none(),
                                    )
                                    .await;
                                }
                                publish_file_touch(
                                    &ctx,
                                    &resolved,
                                    path,
                                    "modified",
                                    &diff,
                                    delta,
                                    params.intent.as_deref(),
                                );
                                publish_file_touch(
                                    &ctx,
                                    &dest_resolved,
                                    dest,
                                    "modified",
                                    &diff,
                                    delta,
                                    params.intent.as_deref(),
                                );
                                touched_paths.push(path.clone());
                                touched_paths.push(dest.clone());
                                if diff.is_empty() {
                                    results.push(format!(
                                        "✓ {}: modified ({} hunks), moved to {}",
                                        path,
                                        chunks.len(),
                                        dest
                                    ));
                                } else {
                                    results.push(format!(
                                        "✓ {}: modified ({} hunks), moved to {}\n{}",
                                        path,
                                        chunks.len(),
                                        dest,
                                        diff
                                    ));
                                }
                            } else {
                                crate::file_history::tracked_write(
                                    &ctx.session_id,
                                    &resolved,
                                    new_contents.as_bytes(),
                                )
                                .await?;
                                super::edit_stats::record(
                                    &ctx,
                                    &old_contents,
                                    &new_contents,
                                    false,
                                )
                                .await;
                                publish_file_touch(
                                    &ctx,
                                    &resolved,
                                    path,
                                    "modified",
                                    &diff,
                                    delta,
                                    params.intent.as_deref(),
                                );
                                touched_paths.push(path.clone());
                                if diff.is_empty() {
                                    results.push(format!(
                                        "✓ {}: modified ({} hunks)",
                                        path,
                                        chunks.len()
                                    ));
                                } else {
                                    results.push(format!(
                                        "✓ {}: modified ({} hunks)\n{}",
                                        path,
                                        chunks.len(),
                                        diff
                                    ));
                                }
                            }
                        }
                        Err(e) => {
                            results.push(format!("✗ {}: {}", path, e));
                        }
                    }
                }
            }
        }

        if results.is_empty() {
            Ok(ToolOutput::new("No changes applied"))
        } else {
            let mut body = results.join("\n");
            config_watch.finish(&mut body);
            let mut unified = String::new();
            let mut after = std::collections::BTreeMap::new();
            for path in before.keys() {
                after.insert(
                    path.clone(),
                    super::file_diff::snapshot(&ctx.resolve_path(Path::new(path))).await,
                );
            }
            let mut combined = std::collections::BTreeSet::new();
            // A simple successful move to a new path can retain the source's
            // coordinates. For overwrites or move chains, keep net per-path
            // diffs instead of hiding destination text that was overwritten.
            for hunk in &hunks {
                if let PatchHunk::UpdateFile {
                    path,
                    move_to: Some(dest),
                    ..
                } = hunk
                    && let (
                        Some(Some((true, old))),
                        Some(Some((false, _))),
                        Some(Some((false, _))),
                        Some(Some((true, new))),
                    ) = (
                        before.get(path),
                        before.get(dest),
                        after.get(path),
                        after.get(dest),
                    )
                    && !combined.contains(path)
                    && !combined.contains(dest)
                {
                    unified.push_str(&super::file_diff::unified(path, dest, old, new));
                    combined.insert(path.clone());
                    combined.insert(dest.clone());
                }
            }
            for (path, old) in before {
                if combined.contains(&path) {
                    continue;
                }
                if let (Some((old_exists, old)), Some(Some((new_exists, new)))) =
                    (old, after.remove(&path))
                {
                    unified.push_str(&super::file_diff::unified(
                        if old_exists || !new_exists {
                            &path
                        } else {
                            "/dev/null"
                        },
                        if new_exists || !old_exists {
                            &path
                        } else {
                            "/dev/null"
                        },
                        &old,
                        &new,
                    ));
                }
            }
            let output = super::file_diff::attach(ToolOutput::new(body), unified);
            if touched_paths.len() == 1 {
                Ok(output.with_title(touched_paths[0].clone()))
            } else {
                Ok(output.with_title(format!("{} files", touched_paths.len())))
            }
        }
    }
}

#[cfg(test)]
#[path = "apply_patch_tests.rs"]
mod apply_patch_tests;
