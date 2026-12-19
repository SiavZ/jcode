// Purpose: Prepare unified file changes, recheck every preimage and apply verified mutations.
// Invariants: Reject duplicate canonical targets and stale content before starting the write loop.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/patch.rs
// ├── crates/jcode-app-core/src/tool/config_edit_notice.rs
// ├── crates/jcode-app-core/src/tool/edit_stats.rs
// ├── crates/jcode-app-core/src/tool/file_lock.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/patch/unified.rs
// ├── crates/jcode-app-core/src/tool/patch_tests.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: similar [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::{Tool, ToolContext, ToolOutput};
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use similar::{ChangeTag, TextDiff};
use std::path::{Path, PathBuf};

pub struct PatchTool;

impl PatchTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Deserialize)]
struct PatchInput {
    patch_text: String,
}

mod unified;
use unified::{FilePatch, parse_patch, render_patch};

#[async_trait]
impl Tool for PatchTool {
    fn name(&self) -> &str {
        "patch"
    }

    fn description(&self) -> &str {
        "Apply a unified diff (---/+++ headers). Prefer apply_patch for Codex patches."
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
        let params: PatchInput = serde_json::from_value(input)?;

        let patches = parse_patch(&params.patch_text)?;

        if patches.is_empty() {
            return Err(anyhow::anyhow!("No valid patches found in input"));
        }

        // Watch config.toml across the whole invocation so an edit that lands
        // on it is reported regardless of which patch produced it.
        let _locks = super::file_lock::lock_all(
            patches
                .iter()
                .map(|patch| ctx.resolve_path(Path::new(&patch.path))),
        )
        .await;
        let config_watch = super::config_edit_notice::ConfigEditWatch::begin();
        let mut results = Vec::new();

        // Validate every file and every hunk before any filesystem mutation.
        // Never apply a later failure after silently overwriting earlier files.
        let mut prepared = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for patch in &patches {
            let path = ctx.resolve_path(Path::new(&patch.path));
            let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            anyhow::ensure!(seen.insert(key), "duplicate patch path: {}", path.display());
            prepared.push(prepare_patch(patch, path).await?);
        }
        // The locks coordinate tools in this process. Recheck preimages too,
        // so edits from an external writer during preflight reject the batch.
        for file in &prepared {
            file.verify_unchanged().await?;
        }
        for (patch, file) in patches.iter().zip(prepared) {
            let (msg, diff) = file.apply(&ctx).await?;
            if diff.is_empty() {
                results.push(format!("✓ {}: {}", patch.path, msg));
            } else {
                results.push(format!("✓ {}: {}\n{}", patch.path, msg, diff));
            }
        }

        let mut body = results.join("\n\n");
        config_watch.finish(&mut body);
        Ok(ToolOutput::new(body))
    }
}

struct PreparedPatch {
    path: PathBuf,
    old: Option<String>,
    new: Option<String>,
    first_line: usize,
    message: String,
}

async fn prepare_patch(patch: &FilePatch, path: PathBuf) -> Result<PreparedPatch> {
    let old = match tokio::fs::read_to_string(&path).await {
        Ok(content) => Some(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        old.is_none() == patch.is_new,
        "{}: {}",
        path.display(),
        if patch.is_new {
            "file already exists"
        } else {
            "file does not exist"
        }
    );
    anyhow::ensure!(
        !patch.hunks.is_empty(),
        "{}: missing hunks; cannot verify contents",
        path.display()
    );
    let content = render_patch(patch, old.as_deref().unwrap_or(""))?;
    anyhow::ensure!(
        !patch.is_delete || content.is_empty(),
        "{}: deletion patch does not cover entire file",
        path.display()
    );
    Ok(PreparedPatch {
        path,
        old,
        new: if patch.is_delete { None } else { Some(content) },
        first_line: patch.hunks.first().map_or(1, |h| h.old_start.max(1)),
        message: if patch.is_delete {
            "deleted".into()
        } else if patch.is_new {
            "created".into()
        } else {
            format!("modified ({} hunks)", patch.hunks.len())
        },
    })
}

impl PreparedPatch {
    async fn verify_unchanged(&self) -> Result<()> {
        let current = match tokio::fs::read_to_string(&self.path).await {
            Ok(content) => Some(content),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            current == self.old,
            "{} changed during patch preflight; no files changed",
            self.path.display()
        );
        Ok(())
    }

    async fn apply(self, ctx: &ToolContext) -> Result<(String, String)> {
        if let Some(new) = &self.new {
            if let Some(parent) = self.path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            crate::file_history::tracked_write(&ctx.session_id, &self.path, new.as_bytes()).await?;
        } else {
            crate::file_history::tracked_remove(&ctx.session_id, &self.path).await?;
        }
        let old = self.old.as_deref().unwrap_or("");
        let new = self.new.as_deref().unwrap_or("");
        super::edit_stats::record(ctx, old, new, false).await;
        let diff = generate_diff(old, new, self.first_line);
        Ok((self.message, diff))
    }
}

/// Generate a compact diff with line numbers (max 30 lines)
fn generate_diff(old: &str, new: &str, start_line: usize) -> String {
    let diff = TextDiff::from_lines(old, new);
    let mut output = String::new();
    let mut line_count = 0;
    const MAX_LINES: usize = 30;

    let mut old_line = start_line;
    let mut new_line = start_line;

    for change in diff.iter_all_changes() {
        if line_count >= MAX_LINES {
            output.push_str("... (diff truncated)\n");
            break;
        }

        let content = change.value().trim_end_matches('\n');
        let (prefix, line_num) = match change.tag() {
            ChangeTag::Delete => {
                let num = old_line;
                old_line += 1;
                if content.trim().is_empty() {
                    continue;
                }
                ("-", num)
            }
            ChangeTag::Insert => {
                let num = new_line;
                new_line += 1;
                if content.trim().is_empty() {
                    continue;
                }
                ("+", num)
            }
            ChangeTag::Equal => {
                old_line += 1;
                new_line += 1;
                continue;
            }
        };

        output.push_str(&format!("{}{} {}\n", line_num, prefix, content));
        line_count += 1;
    }

    output.trim_end().to_string()
}

#[cfg(test)]
#[path = "patch_tests.rs"]
mod tests;
