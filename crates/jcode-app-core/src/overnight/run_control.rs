// Purpose: Apply cancellation and completion to stored runs and retrieve the latest progress card.
// Invariants: Leave terminal runs unchanged on cancellation and persist each transition before writing its event and review.
// Outbound module/file tree:
// crates/jcode-app-core/src/overnight/run_control.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-app-core/src/overnight/manifest.rs
// ├── crates/jcode-overnight-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/overnight/run_control.rs
// └── crates/jcode-app-core/src/overnight.rs
use super::manifest::{latest_manifest, load_manifest, record_event, save_manifest};
use super::{format_progress_card_content, render_review_html};
use anyhow::{Context, Result};
use chrono::Utc;
use jcode_overnight_core::{OvernightManifest, OvernightRunStatus};
use serde_json::json;

pub fn cancel_latest_run() -> Result<OvernightManifest> {
    let mut manifest = latest_manifest()?.context("No overnight runs found")?;
    if matches!(
        manifest.status,
        OvernightRunStatus::Completed | OvernightRunStatus::Failed
    ) {
        return Ok(manifest);
    }
    manifest.status = OvernightRunStatus::CancelRequested;
    manifest.cancel_requested_at = Some(Utc::now());
    save_manifest(&manifest)?;
    record_event(
        &manifest,
        "cancel_requested",
        "User requested overnight cancellation".to_string(),
        json!({}),
        true,
    )?;
    render_review_html(&manifest)?;
    Ok(manifest)
}

pub fn latest_progress_card_content() -> Result<Option<String>> {
    latest_manifest()?
        .map(|manifest| format_progress_card_content(&manifest))
        .transpose()
}

pub(super) fn mark_completed(
    manifest: &OvernightManifest,
    status: OvernightRunStatus,
    summary: &str,
) -> Result<()> {
    let mut updated = load_manifest(&manifest.run_id).unwrap_or_else(|_| manifest.clone());
    updated.status = status;
    updated.completed_at = Some(Utc::now());
    updated.last_activity_at = Utc::now();
    save_manifest(&updated)?;
    record_event(
        &updated,
        "run_completed",
        summary.to_string(),
        json!({ "status": updated.status.label() }),
        true,
    )?;
    render_review_html(&updated)?;
    Ok(())
}
