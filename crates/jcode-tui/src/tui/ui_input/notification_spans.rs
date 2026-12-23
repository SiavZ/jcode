// Purpose: Choose the notifications to show and build their styled spans.
// Invariants: Variation selectors that change glyph width between terminals are removed from notices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// └── external: ratatui [runtime]
use super::super::{TuiState, accent_color, ai_color, dim_color};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

pub(super) fn normalize_repaint_sensitive_notice_text(text: &str) -> String {
    text.replace("⚠️", "⚠")
}

pub(in super::super) fn build_notification_spans(app: &dyn TuiState) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();

    let push_sep = |spans: &mut Vec<Span<'static>>| {
        if !spans.is_empty() {
            spans.push(Span::styled(" · ", Style::default().fg(dim_color())));
        }
    };

    if let Some((recording, text)) = app.voice_input_status() {
        let color = if recording {
            rgb(255, 110, 110)
        } else {
            rgb(140, 200, 255)
        };
        spans.push(Span::styled(text, Style::default().fg(color).bold()));
    }

    if let Some(selection) = app.copy_selection_status() {
        let pane_label = selection.pane.label();
        let label = if selection.has_action {
            if selection.selected_lines > 1 {
                format!(
                    "{} selection · {} chars · {} lines · Enter/Y copy · Esc exit",
                    pane_label, selection.selected_chars, selection.selected_lines
                )
            } else {
                format!(
                    "{} selection · {} chars · Enter/Y copy · Esc exit",
                    pane_label, selection.selected_chars
                )
            }
        } else if selection.dragging {
            format!(
                "{} selection · dragging… · Enter/Y copy · Esc exit",
                pane_label
            )
        } else {
            format!("{} selection · drag to copy", pane_label)
        };
        spans.push(Span::styled(label, Style::default().fg(rgb(140, 220, 200))));
    }

    if let Some(flicker_notice) = super::super::recent_flicker_ui_notice() {
        let copy_badge_ui = app.copy_badge_ui();
        let copy_badge_now = std::time::Instant::now();
        let key = super::super::FLICKER_NOTICE_COPY_KEY;
        let alt_style = if copy_badge_ui.alt_active {
            Style::default().fg(accent_color()).bold()
        } else {
            Style::default().fg(dim_color())
        };
        let shift_style = if copy_badge_ui.shift_active {
            Style::default().fg(accent_color()).bold()
        } else {
            Style::default().fg(dim_color())
        };
        let key_style = if copy_badge_ui.key_is_active(key, copy_badge_now) {
            Style::default().fg(accent_color()).bold()
        } else {
            Style::default().fg(dim_color())
        };

        push_sep(&mut spans);
        spans.push(Span::styled(
            flicker_notice.summary,
            Style::default().fg(rgb(255, 193, 7)),
        ));
        push_sep(&mut spans);
        spans.push(Span::styled(
            flicker_notice.hint,
            Style::default().fg(rgb(140, 180, 255)),
        ));
        spans.push(Span::raw(" "));
        if let Some(success) = copy_badge_ui.feedback_for_key(key, copy_badge_now) {
            let feedback_style = if success {
                Style::default().fg(ai_color()).bold()
            } else {
                Style::default().fg(Color::Red).bold()
            };
            let feedback_text = if success {
                "✓ Copied! "
            } else {
                "✗ Copy failed "
            };
            spans.push(Span::styled(feedback_text, feedback_style));
        }
        spans.extend(super::super::viewport::shortcut_badge_spans(
            key,
            alt_style,
            shift_style,
            key_style,
        ));
    }

    if let Some(notice) = app.status_notice() {
        push_sep(&mut spans);
        spans.push(Span::styled(
            normalize_repaint_sensitive_notice_text(&notice),
            Style::default().fg(accent_color()),
        ));
    }

    // Learned-keybinding nudge: distinct bright color + bold so the user reads
    // it as "the system noticed I'm not using a shortcut", not a normal status.
    if let Some(hint) = app.learn_hint() {
        push_sep(&mut spans);
        spans.push(Span::styled(
            normalize_repaint_sensitive_notice_text(&hint),
            Style::default().fg(rgb(214, 122, 255)).bold(),
        ));
    }

    // Inline hotkey feedback: what a rarely-used chord just did, or the nearest
    // binding for an unbound chord. Cool cyan so it reads as informational.
    if let Some(feedback) = app.hotkey_feedback() {
        push_sep(&mut spans);
        spans.push(Span::styled(
            normalize_repaint_sensitive_notice_text(&feedback),
            Style::default().fg(rgb(102, 204, 221)),
        ));
    }

    if !app.is_processing() {
        let info = app.info_widget_data();
        if let Some(hint) = app.openai_reset_hint() {
            push_sep(&mut spans);
            spans.push(Span::styled(hint, Style::default().fg(rgb(255, 193, 7))));
        }
        if let Some(schedule_notice) =
            crate::tui::scheduled_notification_text(info.ambient_info.as_ref())
        {
            push_sep(&mut spans);
            spans.push(Span::styled(
                schedule_notice,
                Style::default().fg(rgb(140, 180, 255)),
            ));
        }

        if let Some(cache_info) = app.cache_ttl_status()
            && cache_info.expiry_notification_active()
        {
            if cache_info.is_cold {
                let tokens_str = cache_info.cached_tokens.map_or_else(String::new, |t| {
                    if t >= 1_000_000 {
                        format!(" ({:.1}M tok)", t as f64 / 1_000_000.0)
                    } else if t >= 1_000 {
                        format!(" ({}K tok)", t / 1000)
                    } else {
                        format!(" ({} tok)", t)
                    }
                });
                push_sep(&mut spans);
                spans.push(Span::styled(
                    format!("🧊 cache cold{}", tokens_str),
                    Style::default().fg(rgb(140, 180, 255)),
                ));
                // Small gray age since the retention window elapsed, e.g. `1h 1m`.
                spans.push(Span::styled(
                    format!(
                        " {}",
                        crate::tui::format_compact_age(cache_info.cold_for_secs)
                    ),
                    Style::default().fg(dim_color()),
                ));
            } else if cache_info.expiring_soon() {
                let tokens_str = cache_info.cached_tokens.map_or_else(String::new, |t| {
                    if t >= 1_000 {
                        format!(" {}K", t / 1000)
                    } else {
                        format!(" {}", t)
                    }
                });
                // Above a minute, a raw seconds count is hard to read at a
                // glance; show minutes granularity instead.
                let remaining = cache_info.remaining_secs;
                let time_str = if remaining > 60 {
                    format!("{}m", remaining.div_ceil(60))
                } else {
                    format!("{}s", remaining)
                };
                push_sep(&mut spans);
                spans.push(Span::styled(
                    format!("⏳ cache {}{}", time_str, tokens_str),
                    Style::default().fg(rgb(255, 193, 7)),
                ));
            }
        }
    }

    if app.has_stashed_input() {
        push_sep(&mut spans);
        spans.push(Span::styled(
            "📋 stash",
            Style::default().fg(rgb(255, 193, 7)),
        ));
    }

    spans
}
