// Purpose: Build padded Markdown with diagrams for scroll and latency probes.
// Invariants: Preserve the requested diagram override when constructing test content.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// └── crates/jcode-tui/src/tui/app.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// └── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
use super::App;

impl App {
    pub(in crate::tui::app) fn build_scroll_test_content(
        diagrams: usize,
        padding: usize,
        override_diagram: Option<&str>,
    ) -> String {
        let mut out = String::new();
        let intro_lines = padding.max(4);
        for i in 0..intro_lines {
            out.push_str(&format!(
                "Intro line {:02} - quick brown fox jumps over the lazy dog.\n",
                i + 1
            ));
        }

        let diagram_templates = [
            r#"flowchart TD
    A[Start] --> B{Decision}
    B -->|Yes| C[Process 1]
    B -->|No| D[Process 2]
    C --> E[Merge]
    D --> E
    E --> F[End]"#,
            r#"sequenceDiagram
    participant U as User
    participant A as App
    participant S as Service
    U->>A: Scroll request
    A->>S: Render diagram
    S-->>A: PNG
    A-->>U: Draw frame"#,
            r#"stateDiagram-v2
    [*] --> Idle
    Idle --> Scrolling: input
    Scrolling --> Rendering: diagram
    Rendering --> Idle: frame drawn"#,
        ];

        for idx in 0..diagrams {
            let diagram =
                override_diagram.unwrap_or(diagram_templates[idx % diagram_templates.len()]);
            out.push_str("```mermaid\n");
            out.push_str(diagram);
            out.push_str("\n```\n");

            for j in 0..padding {
                out.push_str(&format!(
                    "After diagram {} line {:02} - stretch content for scrolling.\n",
                    idx + 1,
                    j + 1
                ));
            }
        }

        out
    }
}
