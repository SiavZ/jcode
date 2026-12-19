// Purpose: Declare the composer hooks that editing, picker and onboarding code call to refresh the picker preview or submit input.
// Invariants: The App implementation forwards to the inherent methods, so a hook call behaves exactly like the direct call.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/hooks.rs
// └── none
/// Upward calls from composer editing and picker actions.
///
/// Composer edits refresh the inline picker preview, and picker and onboarding
/// actions submit the composer. Those modules call through this trait instead
/// of the inherent methods, so they do not depend on the preview and
/// submission modules that in turn depend on them. `App` implements it in
/// `input/submission.rs` by forwarding to the inherent methods.
pub(in crate::tui::app) trait ComposerHooks {
    /// Forwards to `App::sync_model_picker_preview_from_input`.
    fn sync_model_picker_preview_from_input(&mut self);
    /// Forwards to `App::submit_input`.
    fn submit_input(&mut self);
}
