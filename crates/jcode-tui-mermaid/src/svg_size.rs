// Purpose: Apply the terminal theme and obtain measured SVG dimensions from either renderer backend.
// Invariants: Preserve the natural aspect ratio within the target canvas and report the active measurement backend.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/svg_size.rs
// ├── crates/jcode-tui-mermaid/build.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// └── external: mermaid-rs-renderer [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/svg_size.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// └── crates/jcode-tui-mermaid/src/render_pipeline.rs
#[cfg(feature = "renderer")]
use super::*;
#[cfg(all(
    feature = "renderer",
    not(all(feature = "mmdr-size-api", mmdr_size_api_available))
))]
use mermaid_rs_renderer::render::render_svg;
#[cfg(all(
    feature = "renderer",
    feature = "mmdr-size-api",
    mmdr_size_api_available
))]
use mermaid_rs_renderer::render::{
    measure_svg_dimensions as mmdr_measure_svg_dimensions,
    render_svg_with_dimensions as mmdr_render_svg_with_dimensions,
};

#[cfg(feature = "renderer")]
#[derive(Debug, Clone, Copy)]
pub(super) struct MeasuredSvgDimensions {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) viewbox_width: f32,
    pub(super) viewbox_height: f32,
}

#[cfg(all(
    feature = "renderer",
    not(all(feature = "mmdr-size-api", mmdr_size_api_available))
))]
fn measure_svg_dimensions_from_svg(
    svg_source: &str,
    output_dimensions: Option<(f32, f32)>,
) -> MeasuredSvgDimensions {
    let root_tag = svg_source
        .find("<svg")
        .and_then(|start| {
            let end = svg_source[start..].find('>')? + start;
            Some(&svg_source[start..=end])
        })
        .unwrap_or("");

    let (viewbox_width, viewbox_height) = svg::parse_svg_viewbox_size(root_tag)
        .or_else(|| svg::parse_svg_explicit_size(root_tag))
        .unwrap_or((DEFAULT_RENDER_WIDTH as f32, DEFAULT_RENDER_HEIGHT as f32));

    let (width, height) = if let Some((target_width, target_height)) = output_dimensions {
        let target_width = target_width.max(1.0);
        let target_height = target_height.max(1.0);
        let scale = (target_width / viewbox_width.max(1.0))
            .min(target_height / viewbox_height.max(1.0))
            .max(0.0001);
        (
            (viewbox_width * scale).max(1.0),
            (viewbox_height * scale).max(1.0),
        )
    } else {
        svg::parse_svg_explicit_size(root_tag).unwrap_or((viewbox_width, viewbox_height))
    };

    MeasuredSvgDimensions {
        width,
        height,
        viewbox_width,
        viewbox_height,
    }
}

#[cfg(all(
    feature = "renderer",
    not(all(feature = "mmdr-size-api", mmdr_size_api_available))
))]
pub(super) fn render_svg_for_png(
    layout: &Layout,
    theme: &Theme,
    layout_config: &LayoutConfig,
    output_dimensions: Option<(f32, f32)>,
) -> (String, MeasuredSvgDimensions) {
    let svg_source = render_svg(layout, theme, layout_config);
    let dimensions = measure_svg_dimensions_from_svg(&svg_source, output_dimensions);
    let svg = if let Some((target_width, target_height)) = output_dimensions {
        svg::retarget_svg_for_png(&svg_source, target_width as f64, target_height as f64)
    } else {
        svg_source
    };
    (svg, dimensions)
}

#[cfg(all(
    feature = "renderer",
    feature = "mmdr-size-api",
    mmdr_size_api_available
))]
pub(super) fn render_svg_for_png(
    layout: &Layout,
    theme: &Theme,
    layout_config: &LayoutConfig,
    output_dimensions: Option<(f32, f32)>,
) -> (String, MeasuredSvgDimensions) {
    // Measure the natural (content-hugging) canvas first, then fit it into the
    // requested target box while preserving aspect ratio. Forcing the raw
    // target dimensions letterboxes wide diagrams inside the ~4:3 request box:
    // the PNG (and therefore the transcript placeholder) reserves huge
    // transparent bands above/below the ink. This mirrors the legacy
    // `retarget_svg_for_png` fit semantics.
    let natural = mmdr_measure_svg_dimensions(layout, layout_config, None);
    let fitted = output_dimensions.map(|(target_width, target_height)| {
        let target_width = target_width.max(1.0);
        let target_height = target_height.max(1.0);
        let natural_width = natural.width.max(1.0);
        let natural_height = natural.height.max(1.0);
        let scale = (target_width / natural_width)
            .min(target_height / natural_height)
            .max(0.0001);
        (
            (natural_width * scale).max(1.0),
            (natural_height * scale).max(1.0),
        )
    });
    let dimensions = mmdr_measure_svg_dimensions(layout, layout_config, fitted);
    let svg = mmdr_render_svg_with_dimensions(layout, theme, layout_config, fitted);
    (
        svg,
        MeasuredSvgDimensions {
            width: dimensions.width,
            height: dimensions.height,
            viewbox_width: dimensions.viewbox_width,
            viewbox_height: dimensions.viewbox_height,
        },
    )
}

pub(super) fn render_size_backend() -> &'static str {
    if cfg!(all(feature = "mmdr-size-api", mmdr_size_api_available)) {
        "mmdr-size-api"
    } else {
        "svg-retarget-fallback"
    }
}

/// Terminal-friendly theme (works on dark backgrounds)
#[cfg(feature = "renderer")]
pub fn terminal_theme() -> Theme {
    Theme {
        // Catppuccin-inspired pastel dark theme tuned for jcode's terminal UI.
        // Uses transparent canvas so the rendered PNG integrates with the TUI,
        // while keeping nodes/labels readable against dark panes.
        background: "#00000000".to_string(),
        // Include common Linux-native sans families (DejaVu/Liberation/Noto) so
        // label glyphs still resolve a face when Inter/Segoe UI are not installed
        // (the typical Linux case). resvg matches the first family in this list
        // that exists in the loaded font DB.
        font_family: "Inter, ui-sans-serif, system-ui, -apple-system, Segoe UI, \
                      \"Noto Sans\", \"DejaVu Sans\", \"Liberation Sans\", sans-serif"
            .to_string(),
        font_size: 15.0,
        primary_color: "#313244".to_string(),
        primary_text_color: "#cdd6f4".to_string(),
        primary_border_color: "#b4befe".to_string(),
        line_color: "#74c7ec".to_string(),
        secondary_color: "#45475a".to_string(),
        tertiary_color: "#1e1e2e".to_string(),
        edge_label_background: "#1e1e2eee".to_string(),
        cluster_background: "#181825d9".to_string(),
        cluster_border: "#6c7086".to_string(),
        text_color: "#cdd6f4".to_string(),
        // Sequence diagram colors: soft surfaces with pastel borders so actor
        // boxes, notes, and activations remain distinct without becoming loud.
        sequence_actor_fill: "#313244".to_string(),
        sequence_actor_border: "#89b4fa".to_string(),
        sequence_actor_line: "#7f849c".to_string(),
        sequence_note_fill: "#45475a".to_string(),
        sequence_note_border: "#f9e2af".to_string(),
        sequence_activation_fill: "#1e1e2e".to_string(),
        sequence_activation_border: "#cba6f7".to_string(),
        // Git/journey/mindmap accent cycle.
        git_colors: [
            "#b4befe".to_string(), // lavender
            "#89b4fa".to_string(), // blue
            "#94e2d5".to_string(), // teal
            "#a6e3a1".to_string(), // green
            "#f9e2af".to_string(), // yellow
            "#fab387".to_string(), // peach
            "#eba0ac".to_string(), // maroon
            "#f5c2e7".to_string(), // pink
        ],
        git_inv_colors: [
            "#cba6f7".to_string(), // mauve
            "#74c7ec".to_string(), // sapphire
            "#89dceb".to_string(), // sky
            "#94e2d5".to_string(), // teal
            "#fab387".to_string(), // peach
            "#f38ba8".to_string(), // red
            "#eba0ac".to_string(), // maroon
            "#f2cdcd".to_string(), // flamingo
        ],
        git_branch_label_colors: [
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
            "#1e1e2e".to_string(),
        ],
        git_commit_label_color: "#cdd6f4".to_string(),
        git_commit_label_background: "#313244".to_string(),
        git_tag_label_color: "#1e1e2e".to_string(),
        git_tag_label_background: "#b4befe".to_string(),
        git_tag_label_border: "#cba6f7".to_string(),
        pie_colors: [
            "#cba6f7".to_string(), // mauve
            "#b4befe".to_string(), // lavender
            "#89b4fa".to_string(), // blue
            "#74c7ec".to_string(), // sapphire
            "#89dceb".to_string(), // sky
            "#94e2d5".to_string(), // teal
            "#a6e3a1".to_string(), // green
            "#f9e2af".to_string(), // yellow
            "#fab387".to_string(), // peach
            "#eba0ac".to_string(), // maroon
            "#f38ba8".to_string(), // red
            "#f5c2e7".to_string(), // pink
        ],
        pie_title_text_size: 24.0,
        pie_title_text_color: "#cdd6f4".to_string(),
        pie_section_text_size: 15.0,
        pie_section_text_color: "#1e1e2e".to_string(),
        pie_legend_text_size: 15.0,
        pie_legend_text_color: "#bac2de".to_string(),
        pie_stroke_color: "#181825".to_string(),
        pie_stroke_width: 1.4,
        pie_outer_stroke_width: 1.6,
        pie_outer_stroke_color: "#45475a".to_string(),
        pie_opacity: 0.92,
    }
}
