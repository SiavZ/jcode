// Purpose: Validate page IDs and source formats, read Markdown and PDF data and derive linked-file revisions.
// Invariants: Check PDF signature and bounded reads, enforce per-page and aggregate budgets and show a fallback for unreadable files.
// Outbound module/file tree:
// crates/jcode-base/src/side_panel/document.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: base64 [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/side_panel/document.rs
// ├── crates/jcode-base/src/side_panel.rs
// └── crates/jcode-base/src/side_panel_tests.rs
use anyhow::{Context, Result};
use base64::Engine as _;
use jcode_side_panel_types::{PersistedSidePanelState, SidePanelPageFormat};
use std::hash::{Hash as _, Hasher as _};
use std::io::Read as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum unencoded PDF payload size.
pub const MAX_PDF_BYTES: u64 = 20 * 1024 * 1024;
/// Aggregate decoded PDF budget keeps base64 snapshots within the transport cap.
pub const MAX_SESSION_PDF_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn validate_page_id(page_id: &str) -> Result<()> {
    let page_id = page_id.trim();
    if page_id.is_empty() {
        anyhow::bail!("page_id cannot be empty");
    }
    if page_id.len() > 80 {
        anyhow::bail!("page_id is too long (max 80 characters)");
    }
    if !page_id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        anyhow::bail!("page_id must use only ASCII letters, digits, underscore, dash, or dot");
    }
    if page_id.contains("..") {
        anyhow::bail!("page_id cannot contain '..'");
    }
    if Path::new(page_id).components().count() != 1 {
        anyhow::bail!("page_id cannot contain path separators");
    }
    Ok(())
}

pub(super) fn validate_markdown_source_path(path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());

    let is_markdown = matches!(
        ext.as_deref(),
        Some("md") | Some("markdown") | Some("mdown") | Some("mkd") | Some("mkdn")
    );

    if !is_markdown {
        anyhow::bail!(
            "side_panel load only supports markdown files (.md, .markdown, .mdown, .mkd, .mkdn): {}",
            path.display()
        );
    }

    Ok(())
}

pub(super) fn next_focus_revision(previous: u64) -> u64 {
    now_ms().max(previous.saturating_add(1))
}

pub(super) fn pdf_byte_len(encoded: &str) -> u64 {
    ((encoded.len() / 4) * 3 - encoded.bytes().rev().take_while(|b| *b == b'=').count()) as u64
}

pub(super) fn validate_pdf_budget(
    state: &PersistedSidePanelState,
    replacing: &str,
    new_bytes: u64,
) -> Result<()> {
    let existing: u64 = state
        .pages
        .iter()
        .filter(|p| p.id != replacing && p.format == SidePanelPageFormat::Pdf)
        .filter_map(|p| match std::fs::metadata(&p.file_path) {
            Ok(metadata) => Some(metadata.len()),
            Err(error) => {
                crate::logging::debug(&format!("Cannot size side panel PDF {}: {error}", p.id));
                None
            }
        })
        .filter(|len| *len <= MAX_PDF_BYTES)
        .sum();
    anyhow::ensure!(
        existing.saturating_add(new_bytes) <= MAX_SESSION_PDF_BYTES,
        "session PDF payload exceeds aggregate 32 MiB limit"
    );
    Ok(())
}

pub(super) fn enforce_pdf_budget(
    content: &mut String,
    data: &mut Option<String>,
    budget: &mut u64,
) {
    if let Some(encoded) = data {
        let size = pdf_byte_len(encoded);
        if size > *budget {
            *data = None;
            *content =
                "Unable to load PDF: session PDF payload exceeds aggregate 32 MiB limit.".into();
        } else {
            *budget -= size;
        }
    }
}

pub(super) fn source_format(path: &Path) -> Result<SidePanelPageFormat> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Ok(SidePanelPageFormat::Pdf);
    }
    validate_markdown_source_path(path)
        .with_context(|| "load supports Markdown and PDF (.pdf) files")?;
    Ok(SidePanelPageFormat::Markdown)
}

pub(super) fn read_page_content(
    path: &Path,
    format: SidePanelPageFormat,
) -> Result<(String, Option<String>)> {
    match format {
        SidePanelPageFormat::Markdown => Ok((
            std::fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))?,
            None,
        )),
        SidePanelPageFormat::Pdf => {
            let file = std::fs::File::open(path)
                .with_context(|| format!("failed to read PDF {}", path.display()))?;
            anyhow::ensure!(
                file.metadata()?.len() <= MAX_PDF_BYTES,
                "PDF exceeds 20 MiB limit: {}",
                path.display()
            );
            // Bound the actual read too, in case the source grows after metadata.
            let mut bytes = Vec::new();
            file.take(MAX_PDF_BYTES + 1)
                .read_to_end(&mut bytes)
                .with_context(|| format!("failed to read PDF {}", path.display()))?;
            anyhow::ensure!(
                bytes.len() as u64 <= MAX_PDF_BYTES,
                "PDF exceeds 20 MiB limit: {}",
                path.display()
            );
            anyhow::ensure!(
                bytes.starts_with(b"%PDF-"),
                "invalid PDF signature: {}",
                path.display()
            );
            Ok((
                format!(
                    "PDF document: `{}`\n\nOpen this panel in the desktop app to view the PDF.",
                    path.display()
                ),
                Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
            ))
        }
    }
}

pub(super) fn hydrated_content(
    path: &Path,
    format: SidePanelPageFormat,
) -> (String, Option<String>) {
    read_page_content(path, format).unwrap_or_else(|err| {
        (
            format!("Unable to load {} document: {err:#}", format.as_str()),
            None,
        )
    })
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn linked_file_revision(path: &Path) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);

    match std::fs::metadata(path) {
        Ok(metadata) => {
            metadata.len().hash(&mut hasher);
            metadata.permissions().readonly().hash(&mut hasher);
            let modified = metadata
                .modified()
                .context("read modification time")
                .and_then(|ts| {
                    ts.duration_since(UNIX_EPOCH)
                        .context("modification time predates Unix epoch")
                });
            let timestamp = match modified {
                Ok(dur) => Some((dur.as_secs(), dur.subsec_nanos())),
                Err(error) => {
                    crate::logging::debug(&format!(
                        "Side panel revision for {} omits timestamp: {error:#}",
                        path.display()
                    ));
                    None
                }
            };
            timestamp.hash(&mut hasher);
            "present".hash(&mut hasher);
        }
        Err(_) => {
            "missing".hash(&mut hasher);
        }
    }

    hasher.finish()
}
