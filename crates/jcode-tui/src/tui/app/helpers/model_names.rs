// Purpose: Expose the provider core model family and display name formatters to the TUI.
// Invariants: Use the shared naming implementation so desktop and terminal labels agree.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/model_names.rs
// └── crates/jcode-provider-core/src/model_names/families.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/model_names.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/session_facts.rs
// ├── crates/jcode-tui/src/tui/tui_text_filter.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
//! Human-friendly model names live in `jcode-provider-core` so the TUI and
//! Jcode Desktop render identical labels.
pub(crate) use jcode_provider_core::model_names::{
    pretty_known_model_family, pretty_model_display_name,
};
