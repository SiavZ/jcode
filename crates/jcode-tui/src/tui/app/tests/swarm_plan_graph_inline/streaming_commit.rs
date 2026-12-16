// Purpose: Commit a stream after a text replacement removes its Mermaid block.
// Invariants: An empty commit drops the live preview without adding an assistant message.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── crates/jcode-tui/src/tui/mermaid.rs
use super::*;
use crate::tui::mermaid;

#[test]
fn test_commit_with_emptied_stream_buffer_clears_streaming_preview_diagram() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let hash: u64 = 0x0005_17EA_11ED_0004;
    mermaid::clear_active_diagrams();
    app.is_processing = true;
    app.replace_streaming_text("```mermaid\ngraph TD; A-->B\n```".into());
    mermaid::set_streaming_preview_diagram(hash, 320, 240, Some("preview".into()));

    // Simulate a TextReplace-style rewrite that drops the fenced block the
    // preview was rendered from, leaving the buffer empty while the preview
    // slot is still occupied.
    app.replace_streaming_text(String::new());
    assert_eq!(
        mermaid::get_active_diagrams().first().map(|d| d.hash),
        Some(hash),
        "precondition: replace_streaming_text alone leaves the preview live"
    );

    let committed = app.commit_pending_streaming_assistant_message();

    assert!(!committed, "empty buffer commits nothing");
    assert!(mermaid::get_active_diagrams().is_empty());
}
