// Purpose: Define the composer draft types App stores: image marker provenance, the undo snapshot and the prepared submission.
// Invariants: Only spans recorded in InputImageMarkers own an image; matching [image N] text never does. Invalid saved markers load as empty with a warning.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
use std::sync::Arc;

/// A span is owned only when created by attachment insertion or restored with
/// this metadata. Matching `[image N]` text never establishes ownership.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::tui::app) struct InputImageMarkers {
    pub(super) text: String,
    pub(in crate::tui::app) spans: Vec<(usize, usize, usize)>,
}

impl InputImageMarkers {
    pub(in crate::tui::app) fn from_saved(value: &serde_json::Value) -> Self {
        match value.get("image_markers") {
            None => Self::default(),
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(markers) => markers,
                Err(error) => {
                    crate::logging::warn(&format!(
                        "Invalid saved image marker provenance: {error}"
                    ));
                    Self::default()
                }
            },
        }
    }
}

pub(in crate::tui::app) type InputUndoSnapshot = (
    String,
    usize,
    Arc<Vec<(String, String)>>,
    InputImageMarkers,
    Arc<Vec<String>>,
);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(in crate::tui::app) struct PreparedInput {
    pub raw_input: String,
    // Expanded transport text excludes only explicitly owned image markers.
    pub expanded: String,
    pub images: Vec<(String, String)>,
    pub image_markers: InputImageMarkers,
    // Normal preparation saves expanded raw text for command classification.
    // Legacy synthetic drafts fall back to raw_input, never transport text.
    pub routing_input: Option<String>,
    pub pasted_contents: Vec<String>,
}
