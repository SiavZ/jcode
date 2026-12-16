// Purpose: Toggle prompt history from the remote key handler.
// Invariants: Alt+E changes history visibility without inserting text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/prompt_history_keys.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_alt_e_toggles_prompt_history_without_typing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let before = crate::tui::ui::viewport::prompt_history_expanded();
    rt.block_on(app.handle_remote_key(KeyCode::Char('e'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    assert!(app.input.is_empty(), "Alt+E must not type: {:?}", app.input);
    assert_ne!(crate::tui::ui::viewport::prompt_history_expanded(), before);
    crate::tui::ui::viewport::toggle_prompt_history_expanded();
}
