// Purpose: Render the runtime facts below identity rows and measure both standalone and overview forms.
// Invariants: Reserve pending startup slots and keep a distinct footer fact out of the standalone body.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_runtime_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// └── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
//! Session identity, selected account and runtime details for the info panel.

use super::InfoWidgetData;
use super::frame::{self, Framed};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Content rows the Runtime widget renders, mirroring [`render_model_widget`].
#[cfg(test)]
pub(super) fn runtime_height(data: &InfoWidgetData) -> u16 {
    super::identity::identity_lines(data, 200).len() as u16
        + runtime_frame_rows(data).0.len() as u16
}

/// Content rows in the unframed overview, which retains every runtime fact.
pub(super) fn overview_runtime_height(data: &InfoWidgetData) -> u16 {
    super::identity::identity_lines(data, 200).len() as u16 + runtime_rows(data).len() as u16
}

/// Overview rows used by the Runtime section, mirroring [`render_sections`](super::content::render_sections).
pub(in crate::tui) fn model_info_height(data: &InfoWidgetData) -> u16 {
    overview_runtime_height(data)
}

pub(super) fn runtime_has_data(data: &InfoWidgetData) -> bool {
    overview_runtime_height(data) > 0
}

/// Keep a distinct runtime fact on the border without duplicating body facts.
pub(super) fn render_model_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let max_len = inner.width as usize;
    let (rows, footer) = runtime_frame_rows(data);
    let mut lines = super::identity::identity_lines(data, inner.width);
    lines.extend(rows.into_iter().map(|row| row.into_line(max_len)));
    let framed = Framed::body(lines).title(frame::label("Runtime"));
    match footer {
        Some(footer) => framed.footer_right(footer.into_line(max_len)),
        None => framed,
    }
}

/// Overview section: every runtime fact as a row, no border.
pub(super) fn render_model_info(data: &InfoWidgetData, inner: Rect) -> Vec<Line<'static>> {
    let max_len = inner.width.saturating_sub(2) as usize;
    let mut lines = super::identity::identity_lines(data, inner.width);
    lines.extend(
        runtime_rows(data)
            .into_iter()
            .map(|row| row.into_line(max_len)),
    );
    lines
}

/// Only move a fact when another nonempty fact remains, never a startup spacer.
/// The overview still uses the complete, unchanged runtime row list.
fn runtime_frame_rows(data: &InfoWidgetData) -> (Vec<RuntimeRow>, Option<RuntimeRow>) {
    let mut rows = runtime_rows(data);
    if rows.iter().filter(|row| !row.text.is_empty()).count() > 1 {
        let index = ["⚡", "☁"]
            .iter()
            .find_map(|icon| rows.iter().position(|row| row.icon == *icon));
        if let Some(index) = index {
            let footer = rows.remove(index);
            return (rows, Some(footer));
        }
    }
    (rows, None)
}

struct RuntimeRow {
    icon: &'static str,
    icon_color: Color,
    text: String,
    text_color: Color,
}

impl RuntimeRow {
    fn into_line(self, max_len: usize) -> Line<'static> {
        let line = if self.icon.is_empty() {
            Line::from(Span::styled(
                self.text,
                Style::default().fg(self.text_color),
            ))
        } else {
            Line::from(vec![
                Span::styled(
                    format!("{} ", self.icon),
                    Style::default().fg(self.icon_color),
                ),
                Span::styled(self.text, Style::default().fg(self.text_color)),
            ])
        };
        jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, max_len)
    }
}

fn runtime_rows(data: &InfoWidgetData) -> Vec<RuntimeRow> {
    let accent = rgb(140, 180, 255);
    let muted = rgb(140, 140, 150);
    let mut rows = Vec::new();

    let is_openai = data
        .provider_name
        .as_deref()
        .is_some_and(|provider| provider.trim().to_ascii_lowercase().starts_with("openai"));
    if is_openai && let Some(tier) = data.service_tier.as_deref().and_then(short_service_tier) {
        rows.push(RuntimeRow {
            icon: "⚡",
            icon_color: rgb(200, 140, 255),
            text: if tier.contains(" ← ") || tier.ends_with(" ?") {
                tier.to_string()
            } else {
                format!("{tier} tier")
            },
            text_color: rgb(200, 140, 255),
        });
    }

    if let Some(upstream) = non_empty(data.upstream_provider.as_deref()) {
        rows.push(RuntimeRow {
            icon: "☁",
            icon_color: accent,
            text: format!("via {upstream}"),
            text_color: rgb(220, 190, 120),
        });
    }

    // The initial remote snapshot normally supplies the tier row.
    // Keep two transient slots so applying it does not push Changes down. Never
    // guess either value, and never retain slots after the owner clears pending.
    if data.startup_runtime_pending {
        while rows.len() < 2 {
            rows.push(RuntimeRow {
                icon: "",
                icon_color: muted,
                text: if rows.is_empty() {
                    "Loading…".into()
                } else {
                    String::new()
                },
                text_color: muted,
            });
        }
    }

    rows
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn short_service_tier(service_tier: &str) -> Option<&str> {
    let service_tier = service_tier.trim();
    if service_tier.is_empty() || service_tier == "off" || service_tier == "default" {
        return None;
    }
    Some(match service_tier {
        "priority" => "fast",
        "ultrafast" => "ultrafast",
        "flex" => "flex",
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::info_widget::{AuthMethod, InfoWidgetData};

    fn data() -> InfoWidgetData {
        InfoWidgetData {
            model: Some("gpt-5-codex".to_string()),
            reasoning_effort: Some("high".to_string()),
            service_tier: Some("priority".to_string()),
            provider_name: Some("openai".to_string()),
            auth_method: AuthMethod::OpenAIOAuth,
            working_dir: Some("/home/me/jcode".to_string()),
            ..Default::default()
        }
    }

    fn text(lines: Vec<Line<'static>>) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn runtime_widget_retains_model_provider_and_auth_while_idle() {
        let mut d = data();
        d.connection_type = Some("websocket".to_string());
        d.tokens_per_second = Some(61.7);
        let out = text(render_model_widget(&d, Rect::new(0, 0, 30, 8)).all_lines());
        assert!(out.contains("Codex"), "{out}");
        assert!(out.contains("high"), "{out}");
        assert!(out.contains("openai"), "{out}");
        assert!(out.contains("OAuth"), "{out}");
        assert!(out.contains("fast tier"), "{out}");
        assert!(!out.contains("websocket"), "{out}");
        assert!(!out.contains("tok/s"), "{out}");
    }

    #[test]
    fn compact_tier_reports_keep_reported_tier_visible() {
        let mut d = data();
        for status in ["default ← Ultrafast", "Ultrafast ?"] {
            d.service_tier = Some(status.into());
            let out = text(render_model_info(&d, Rect::new(0, 0, 34, 8)));
            assert!(out.contains(status), "{out}");
            assert!(!out.contains(" tier"), "{out}");
            let framed = text(render_model_widget(&d, Rect::new(0, 0, 38, 8)).all_lines());
            assert!(framed.contains(status), "{framed}");
            for width in [18, 24, 34] {
                let lines = render_model_info(&d, Rect::new(0, 0, width, 8));
                for line in &lines {
                    assert!(line.width() <= width as usize, "{line:?}");
                }
                if status.starts_with("default") {
                    assert!(text(lines).contains("default"));
                }
            }
        }
    }

    #[test]
    fn service_tier_only_for_openai() {
        let mut d = data();
        d.provider_name = Some("deepseek".to_string());
        assert!(
            !text(render_model_widget(&d, Rect::new(0, 0, 30, 8)).all_lines()).contains("tier")
        );
        for tier in [None, Some("off"), Some("default")] {
            let mut d = data();
            d.service_tier = tier.map(str::to_string);
            assert!(runtime_rows(&d).is_empty(), "tier {tier:?}");
        }
    }

    #[test]
    fn identity_only_session_keeps_runtime_widget() {
        let mut d = data();
        d.service_tier = None;
        assert!(runtime_has_data(&d));
        assert_eq!(runtime_height(&d), 2);
    }

    #[test]
    fn footer_moves_facts_once_and_preserves_overview() {
        for (upstream, tps, expected) in [
            (Some("fireworks"), None, "fast tier"),
            (Some("fireworks"), Some(61.7), "fast tier"),
        ] {
            let mut d = data();
            d.upstream_provider = upstream.map(str::to_string);
            d.tokens_per_second = tps;
            let overview = text(render_model_info(&d, Rect::new(0, 0, 80, 8)));
            let (rows, footer) = runtime_frame_rows(&d);
            let footer = footer.expect("multiple facts should populate footer");
            assert_eq!(footer.text, expected);
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|row| row.text != expected));
            let framed = render_model_widget(&d, Rect::new(0, 0, 80, 8));
            assert_eq!(framed.lines.len() as u16, runtime_height(&d));
            assert_eq!(text(framed.all_lines()).matches(expected).count(), 1);
            assert_eq!(overview.matches(expected).count(), 1);
        }
    }

    #[test]
    fn single_facts_keep_body_without_placeholder_footer() {
        for icon in ["⚡", "☁"] {
            let mut d = data();
            d.service_tier = (icon == "⚡").then(|| "priority".into());
            d.upstream_provider = (icon == "☁").then(|| "fireworks".into());
            let (rows, footer) = runtime_frame_rows(&d);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].icon, icon);
            assert!(footer.is_none());
            assert_eq!(runtime_height(&d), 3);
        }
    }

    #[test]
    fn startup_slots_keep_height_without_placeholder_footer() {
        for tier in [None, Some("priority")] {
            let mut d = data();
            d.service_tier = tier.map(str::to_string);
            d.startup_runtime_pending = true;
            let (rows, footer) = runtime_frame_rows(&d);
            assert_eq!(rows.len(), 2);
            assert_eq!(runtime_height(&d), 4);
            assert!(footer.is_none());
        }
    }

    #[test]
    fn invalid_throughput_is_omitted_without_placeholder_footer() {
        for tps in [0.0, 0.1, -1.0, f32::NAN, f32::INFINITY] {
            let mut d = data();
            d.tokens_per_second = Some(tps);
            let (rows, footer) = runtime_frame_rows(&d);
            assert_eq!(rows.len(), 1);
            assert!(footer.is_none());
        }
    }

    #[test]
    fn overview_height_counts_all_facts_including_moved_footer() {
        let mut d = data();
        d.upstream_provider = Some("fireworks".into());
        d.tokens_per_second = Some(61.7);
        let overview = render_model_info(&d, Rect::new(0, 0, 80, 8));
        assert_eq!(overview.len() as u16, overview_runtime_height(&d));
        assert_eq!(overview_runtime_height(&d), runtime_height(&d) + 1);
        d.startup_runtime_pending = true;
        d.service_tier = None;
        d.upstream_provider = None;
        d.tokens_per_second = None;
        assert_eq!(
            render_model_info(&d, Rect::new(0, 0, 80, 8)).len() as u16,
            overview_runtime_height(&d)
        );
        assert_eq!(overview_runtime_height(&d), 4);
    }

    #[test]
    fn height_matches_rendered_rows_and_omits_connection_and_session() {
        let mut d = data();
        d.upstream_provider = Some("fireworks".to_string());
        d.connection_type = Some("websocket".to_string());
        d.session_name = Some("sauropod".to_string());
        d.session_count = Some(3);
        let framed = render_model_widget(&d, Rect::new(0, 0, 30, 8));
        assert_eq!(framed.lines.len() as u16, runtime_height(&d));
        let rendered = text(framed.all_lines());
        assert!(rendered.contains("via fireworks"), "{rendered}");
        assert!(!rendered.contains("websocket"), "{rendered}");
        assert!(!rendered.contains("sauropod"), "{rendered}");
        assert!(!rendered.contains("3 sessions"), "{rendered}");
    }
}

#[cfg(test)]
mod identity_limit_tests {
    use super::*;
    use crate::tui::info_widget::{AuthMethod, UsageInfo, UsageProvider, WindowAccount};

    #[test]
    fn idle_panel_keeps_selected_model_account_limits_and_fits_unicode_cells() {
        let mut data = InfoWidgetData {
            model: Some("claude-sonnet-4-6".into()),
            provider_name: Some("Anthropic".into()),
            auth_method: AuthMethod::AnthropicOAuth,
            window_account: Some(WindowAccount {
                label: "work".into(),
                pinned: true,
                is_default: false,
            }),
            usage_info: Some(UsageInfo {
                provider: UsageProvider::Anthropic,
                available: true,
                primary_limit_label: Some("5h".into()),
                five_hour: 0.75,
                secondary_limit_label: Some("Weekly".into()),
                seven_day: 0.2,
                ..Default::default()
            }),
            ..Default::default()
        };
        let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
        for fact in [
            "Sonnet",
            "anthropic",
            "OAuth",
            "Account work",
            "25% left",
            "80% left",
        ] {
            assert!(text.contains(fact), "{fact}: {text}");
        }
        data.model = Some("gpt-5.3-codex".into());
        data.provider_name = Some("OpenAI".into());
        data.auth_method = AuthMethod::OpenAIOAuth;
        data.window_account.as_mut().unwrap().label = "personal".into();
        data.usage_info.as_mut().unwrap().provider = UsageProvider::OpenAI;
        data.usage_info.as_mut().unwrap().five_hour = 0.1;
        let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
        for fact in ["Codex", "openai", "Account personal", "90% left"] {
            assert!(text.contains(fact), "{fact}: {text}");
        }
        assert!(!text.contains("work"), "{text}");
        assert!(!text.contains("25% left"), "{text}");
        data.provider_name = Some("提供者 with a very long provider name".into());
        data.window_account.as_mut().unwrap().label = "職場👩‍💻account with a very long label".into();
        for width in [1, 4, 9, 20, 32, 44] {
            for row in crate::tui::info_widget::dock_text_lines(&data, width + 2) {
                assert!(
                    unicode_width::UnicodeWidthStr::width(row.as_str()) <= width as usize,
                    "width {width}: {row}"
                );
            }
        }
    }
}
