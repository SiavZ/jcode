// Purpose: Build the status spans for streaming, running tools, background tasks and swarm steps.
// Invariants: Live status is cut to one terminal row and the spinner stays until the turn is finished.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/live_status.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui/src/tui/ui_input/status_labels.rs
// └── external: ratatui [runtime]
use super::super::inline_interactive_ui::format_elapsed;
use super::super::{TuiState, ai_color, dim_color, queued_color};
use super::status_labels::{
    collect_transport_context_labels, display_connection_type, format_stream_tokens,
    normalize_status_detail, streaming_liveness_label,
};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Shared by the open session status line and its lightweight todo-lane observer.
/// No provider or worker state is inferred here: absent telemetry stays absent.
pub(in super::super) fn live_processing_status_line(
    status: &crate::protocol::SwarmLiveStatus,
    stale_secs: Option<f32>,
    spinner: &'static str,
) -> Line<'static> {
    let single_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let elapsed = format_elapsed(status.elapsed_ms as f32 / 1000.0);
    let normalized_detail = status
        .status_detail
        .as_deref()
        .and_then(normalize_status_detail)
        .filter(|detail| crate::protocol::parse_turn_step_detail(detail).is_none())
        .filter(|detail| {
            !(status.phase == "streaming"
                && matches!(detail.as_str(), "opening websocket" | "verifying websocket"))
        });
    let transport = collect_transport_context_labels(
        normalized_detail,
        status
            .connection_type
            .as_deref()
            .map(display_connection_type),
        None,
    );
    let tokens = match (status.input_tokens, status.output_tokens) {
        (None, None) => None,
        (input, output) => Some(format!(
            "↑{} ↓{}",
            input
                .map(format_stream_tokens)
                .unwrap_or_else(|| "?".into()),
            output
                .map(format_stream_tokens)
                .unwrap_or_else(|| "?".into())
        )),
    };
    let mut spans = match status.phase.as_str() {
        "serverless_wait" => vec![
            Span::styled(spinner, Style::default().fg(ai_color())),
            Span::styled(
                format!(" waiting for serverless reply… {elapsed}"),
                Style::default().fg(dim_color()),
            ),
        ],
        "running" => {
            let mut spans = vec![
                Span::styled(spinner, Style::default().fg(ai_color())),
                Span::styled(
                    format!(" working… {elapsed}"),
                    Style::default().fg(dim_color()),
                ),
            ];
            if let Some(activity) = &status.tool_intent {
                spans.push(Span::styled(
                    format!(" · {}", single_line(activity)),
                    Style::default().fg(ai_color()),
                ));
            }
            spans
        }
        "running_tool" => running_tool_header_spans(
            spinner,
            &single_line(status.tool_name.as_deref().unwrap_or("tool")),
            &elapsed,
            status.tool_intent.as_deref().map(single_line).as_deref(),
            ai_color(),
        ),
        "streaming" => {
            let phase_label = if status.stream_message_ended {
                let step = status
                    .status_detail
                    .as_deref()
                    .and_then(crate::protocol::parse_turn_step_detail)
                    .unwrap_or("response received, waiting for server");
                format!("{}…", single_line(step))
            } else {
                "streaming…".to_string()
            };
            let liveness =
                streaming_liveness_label(elapsed.clone(), stale_secs, status.stream_message_ended);
            let mut label = format!("{phase_label} {liveness}");
            if let Some(tps) = status.output_tps_milli {
                label.push_str(&format!(" · {:.1} tps", tps as f64 / 1000.0));
            }
            let has_warning = !status.stream_message_ended && stale_secs.is_some_and(|s| s > 2.0);
            streaming_status_spans(spinner, label, status.stream_message_ended, has_warning, "")
        }
        "sending" | "thinking" | "connecting" => {
            let label = if status.phase == "connecting" {
                match status.connection_phase.as_deref().unwrap_or("connecting") {
                    "authenticating" => "refreshing auth",
                    "sending_request" => "sending context",
                    "waiting_for_response" => "waiting for response",
                    phase => phase,
                }
            } else {
                status.phase.as_str()
            };
            vec![
                Span::styled(spinner, Style::default().fg(ai_color())),
                Span::styled(
                    format!(" {}… {elapsed}", single_line(label)),
                    Style::default().fg(dim_color()),
                ),
            ]
        }
        _ => {
            let reason = status
                .stop_reason
                .as_deref()
                .or(status.status_detail.as_deref())
                .unwrap_or(match status.phase.as_str() {
                    "completed" | "done" => "completed",
                    "failed" | "crashed" => "failed",
                    "stopped" => "stopped",
                    "cancelled" => "cancelled",
                    "waiting" => "waiting",
                    "blocked" => "blocked",
                    "waiting_network" => "network disconnected, waiting to retry",
                    "ready" => "ready",
                    "queued" => "queued",
                    _ => "idle",
                });
            let glyph = match status.phase.as_str() {
                "completed" | "done" => "✓",
                "failed" | "crashed" => "✗",
                "waiting" => "◷",
                "blocked" => "⊘",
                _ => "◼",
            };
            return Line::from(vec![Span::styled(
                format!("{glyph} {} · {elapsed}", single_line(reason)),
                Style::default().fg(rgb(225, 165, 90)),
            )]);
        }
    };
    if let Some(tokens) = tokens {
        spans.push(Span::styled(
            format!(" · {tokens}"),
            Style::default().fg(dim_color()),
        ));
    }
    for label in transport {
        spans.push(Span::styled(
            format!(" · {}", single_line(&label)),
            Style::default().fg(dim_color()),
        ));
    }
    Line::from(spans)
}

pub(super) fn live_status_snapshot(
    app: &dyn TuiState,
    elapsed: f32,
) -> crate::protocol::SwarmLiveStatus {
    let (input, output) = app.streaming_tokens();
    crate::protocol::SwarmLiveStatus {
        elapsed_ms: (elapsed * 1000.0) as u64,
        // 0 means the provider has not reported usage yet. Treat it as absent
        // so the status line does not show a misleading "↑0 ↓0".
        input_tokens: (input > 0).then_some(input),
        output_tokens: (output > 0).then_some(output),
        output_tps_milli: app.output_tps().map(|tps| (tps * 1000.0) as u64),
        connection_type: app.connection_type(),
        status_detail: app.status_detail(),
        stream_message_ended: app.stream_message_ended(),
        ..Default::default()
    }
}

/// Background launches finish their tool call immediately, but the work must
/// remain visible while the agent moves on: Claude Code's `1 shell · ↓ to
/// manage` pill (see `dialog::task_pill`), reversed once ↓ selects it.
pub(super) fn status_with_background_tasks(
    foreground: Line<'static>,
    pill: Option<&str>,
    pill_selected: bool,
    width: usize,
    processing: bool,
) -> Line<'static> {
    use jcode_tui_render::truncate_line_with_ellipsis_to_width as fit;

    let Some(pill) = pill else {
        return fit(&foreground, width);
    };
    let pill_style = Style::default().fg(ai_color());
    let background = Line::from(vec![
        Span::styled(
            pill.to_string(),
            if pill_selected {
                pill_style.add_modifier(Modifier::REVERSED)
            } else {
                pill_style
            },
        ),
        Span::styled(
            if pill_selected {
                " · enter to view tasks"
            } else {
                " · ↓ to manage"
            },
            Style::default().fg(dim_color()),
        ),
    ]);
    // Idle tips must not displace actual work. While processing, reserve space
    // for both activities rather than letting a long foreground intent hide bg.
    if !processing || foreground.width() == 0 || width < 24 {
        return fit(&background, width);
    }
    let background_width = background.width().min(width / 2);
    let mut line = fit(&foreground, width.saturating_sub(background_width + 3));
    line.spans
        .push(Span::styled(" · ", Style::default().fg(dim_color())));
    line.spans.extend(fit(&background, background_width).spans);
    line
}

pub(super) fn running_tool_header_spans(
    spinner: &'static str,
    name: &str,
    elapsed: &str,
    detail: Option<&str>,
    anim_color: Color,
) -> Vec<Span<'static>> {
    let mut spans = vec![
        Span::styled(spinner, Style::default().fg(anim_color)),
        Span::styled(
            format!(" running {name}… {elapsed}"),
            Style::default().fg(dim_color()),
        ),
    ];
    if let Some(detail) = detail {
        spans.push(Span::styled(
            format!(" · {}", detail),
            Style::default().fg(anim_color).bold(),
        ));
    }
    spans
}

/// Append the "+N queued" suffix span (in the queued accent color) when there
/// are queued follow-up messages. Centralizes the repeated check/styling shared
/// by every processing-status branch in `draw_status`.
pub(super) fn push_queued_suffix(spans: &mut Vec<Span<'static>>, queued_suffix: &str) {
    if !queued_suffix.is_empty() {
        spans.push(Span::styled(
            queued_suffix.to_string(),
            Style::default().fg(queued_color()),
        ));
    }
}

pub(super) fn streaming_status_spans(
    spinner: &'static str,
    status_text: String,
    _stream_message_ended: bool,
    has_warning: bool,
    queued_suffix: &str,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    spans.push(Span::styled(spinner, Style::default().fg(ai_color())));
    spans.push(Span::styled(
        format!(" {}", status_text),
        Style::default().fg(if has_warning {
            rgb(255, 193, 7)
        } else {
            dim_color()
        }),
    ));
    push_queued_suffix(&mut spans, queued_suffix);
    spans
}
