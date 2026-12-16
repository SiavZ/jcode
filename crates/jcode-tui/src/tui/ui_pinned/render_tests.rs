// Purpose: Exercise diagram placement alongside wrapped Markdown prose and tables.
// Invariants: Diagram ordering and following text survive inline placement. Disabling native image support preserves source text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned/render_tests.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_tests.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn render_side_panel_markdown_keeps_text_after_mermaid_block() {
    let page = sample_mermaid_page(
        "This is some text above the diagram.\n\n```mermaid\nflowchart TD\n    A[Start] --> B[Do the thing]\n    B --> C[Done]\n```\n\nThis is some text below the diagram.",
    );

    let rendered = with_mermaid_placeholder_mode(|| {
        render_side_panel_markdown_cached(&page, Rect::new(0, 0, 36, 30), true, true)
    });
    let text: Vec<String> = rendered
        .lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();

    assert!(
        text.iter()
            .any(|line| line.contains("This is some text above the diagram.")),
        "expected text above mermaid block in rendered lines: {:?}",
        text
    );
    assert!(
        text.iter()
            .any(|line| line.contains("This is some text below the diagram.")),
        "expected text below mermaid block in rendered lines: {:?}",
        text
    );
    if let Some(placement) = rendered.image_placements.first() {
        assert!(
            placement.rows < 30,
            "image should not consume the full side-panel height when trailing text exists"
        );
    }
}

#[test]
fn render_side_panel_markdown_late_mermaid_keeps_reasonable_rows() {
    let mut content = String::new();
    for i in 0..24 {
        content.push_str(&format!("Paragraph {} before chart.\n\n", i + 1));
    }
    content.push_str(
            "```mermaid\nxychart-beta\n    title \"Volume\"\n    x-axis [A, B, C, D]\n    y-axis \"Count\" 0 --> 100\n    bar [10, 50, 80, 30]\n```\n\nTail text after chart.\n",
        );

    let page = sample_mermaid_page(content);

    let rendered = with_mermaid_placeholder_mode(|| {
        render_side_panel_markdown_cached(&page, Rect::new(0, 0, 48, 30), true, true)
    });

    let placement = rendered
        .image_placements
        .first()
        .expect("expected mermaid image placement");

    assert!(
        placement.rows >= 8,
        "late side-panel mermaid should not collapse to tiny height: {} rows",
        placement.rows
    );
}

#[test]
fn render_side_panel_markdown_reserves_blank_rows_for_mermaid_placement() {
    let page = sample_mermaid_page(
        "Intro text.\n\n```mermaid\nflowchart TD\n    A[Start] --> B[Done]\n```\n",
    );

    let rendered = with_mermaid_placeholder_mode(|| {
        render_side_panel_markdown_cached(&page, Rect::new(0, 0, 36, 24), true, true)
    });

    assert_eq!(
        rendered.image_placements.len(),
        1,
        "expected one mermaid image placement"
    );
    let placement = &rendered.image_placements[0];
    assert!(placement.rows >= SIDE_PANEL_INLINE_IMAGE_MIN_ROWS);
    let reserved = &rendered.lines
        [placement.after_text_line..placement.after_text_line + placement.rows as usize];
    assert!(
        reserved.iter().all(|line| line.width() == 0),
        "expected reserved side-panel image rows to remain blank placeholders: {:?}",
        reserved
    );
}

#[test]
fn render_side_panel_markdown_multiple_mermaids_create_ordered_placements() {
    let page = sample_mermaid_page(
        "Alpha\n\n```mermaid\nflowchart TD\n    A --> B\n```\n\nBetween\n\n```mermaid\nflowchart TD\n    C --> D\n```\n\nOmega\n",
    );

    let rendered = with_mermaid_placeholder_mode(|| {
        render_side_panel_markdown_cached(&page, Rect::new(0, 0, 40, 28), true, true)
    });

    assert_eq!(
        rendered.image_placements.len(),
        2,
        "expected two mermaid placements"
    );
    assert!(
        rendered.image_placements[0].after_text_line < rendered.image_placements[1].after_text_line,
        "expected mermaid placements to preserve document order: {:?}",
        rendered
            .image_placements
            .iter()
            .map(|p| (p.after_text_line, p.rows))
            .collect::<Vec<_>>()
    );
}

#[test]
fn render_side_panel_markdown_without_native_protocol_shows_mermaid_source() {
    let page = sample_mermaid_page("```mermaid\nflowchart TD\n    A --> B\n```\n");

    // Pin protocol availability OFF for this thread: PICKER is a
    // process-global OnceLock that other tests (e.g. the mermaid
    // flicker-bench debug test) initialize as a side effect, and
    // VIDEO_EXPORT_MODE is a process-global atomic, so without the override
    // this test is order-dependent under a parallel test run.
    let rendered = with_serialized_mermaid_state(|| {
        crate::tui::mermaid::with_image_protocol_override(Some(false), || {
            render_side_panel_markdown_cached(&page, Rect::new(0, 0, 36, 20), false, true)
        })
    });
    let text: Vec<String> = rendered
        .lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();

    assert!(
        rendered.image_placements.is_empty(),
        "expected no image placement without protocol support: {:?}",
        rendered.image_placements.len()
    );
    assert!(
        text.iter().any(|line| line.contains("┌─ mermaid")),
        "expected a Mermaid source-code header without a native image protocol: {:?}",
        text
    );
    assert!(
        text.iter().any(|line| line.contains("flowchart TD")),
        "expected readable Mermaid source without a native image protocol: {:?}",
        text
    );
}

#[test]
fn render_side_panel_markdown_trailing_text_reduces_mermaid_rows() {
    let chart = "```mermaid\nxychart-beta\n    title \"Volume\"\n    x-axis [A, B, C, D]\n    y-axis \"Count\" 0 --> 100\n    bar [10, 50, 80, 30]\n```\n";
    let page_without_tail = sample_mermaid_page(chart);
    let page_with_tail = sample_mermaid_page(format!("{chart}\nTail text after chart.\n"));

    let (without_tail, with_tail) = with_mermaid_placeholder_mode(|| {
        (
            render_side_panel_markdown_cached(
                &page_without_tail,
                Rect::new(0, 0, 48, 30),
                true,
                true,
            ),
            render_side_panel_markdown_cached(&page_with_tail, Rect::new(0, 0, 48, 30), true, true),
        )
    });

    let rows_without_tail = without_tail
        .image_placements
        .first()
        .expect("expected mermaid placement without trailing text")
        .rows;
    let rows_with_tail = with_tail
        .image_placements
        .first()
        .expect("expected mermaid placement with trailing text")
        .rows;

    assert!(
        rows_without_tail >= rows_with_tail,
        "trailing text should not increase image rows: without tail {}, with tail {}",
        rows_without_tail,
        rows_with_tail
    );
}

#[test]
fn render_side_panel_markdown_wraps_long_text_lines() {
    let page = crate::side_panel::SidePanelPage {
            id: "wrap_demo".to_string(),
            title: "Wrap Demo".to_string(),
            file_path: "wrap_demo.md".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "This is a deliberately long side panel line that should wrap instead of overflowing the pane.".to_string(),
            updated_at_ms: 1,
        };

    let rendered = render_side_panel_markdown_cached(&page, Rect::new(0, 0, 18, 30), false, false);

    let non_empty: Vec<&Line<'_>> = rendered
        .lines
        .iter()
        .filter(|line| line.width() > 0)
        .collect();

    assert!(
        non_empty.len() >= 2,
        "expected long side panel text to wrap: {:?}",
        rendered.lines
    );
    assert!(
        non_empty.iter().all(|line| line.width() <= 18),
        "expected wrapped side panel lines to fit width 18: {:?}",
        rendered.lines
    );
}

#[test]
fn render_side_panel_markdown_keeps_table_rows_intact() {
    let page = crate::side_panel::SidePanelPage {
        id: "table_demo".to_string(),
        title: "Table Demo".to_string(),
        file_path: "table_demo.md".to_string(),
        format: crate::side_panel::SidePanelPageFormat::Markdown,
        pdf_data: None,
        source: crate::side_panel::SidePanelPageSource::Managed,
        content:
            "| # | Principle | Story Ready |\n| - | - | - |\n| 1 | Customer Obsession | unchecked |"
                .to_string(),
        updated_at_ms: 1,
    };

    let rendered = render_side_panel_markdown_cached(&page, Rect::new(0, 0, 24, 20), false, false);
    let text: Vec<String> = rendered
        .lines
        .iter()
        .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();

    assert!(
        text.iter().any(|line| line.contains("─┼─")),
        "expected separator line to remain intact: {:?}",
        text
    );
    assert!(
        text.iter()
            .any(|line| line.matches('│').count() == 2 && line.contains("Cust")),
        "expected a single intact table row line: {:?}",
        text
    );
}
