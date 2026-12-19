// Purpose: Render stable worker summaries in chat and detailed live cards, transcript tails and todo progress on demand.
// Invariants: Exclude changing elapsed times and tool progress from chat and fit live details to their row budget.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// └── crates/jcode-tui-render/src/swarm_gallery_tests.rs
use super::labels::{clamp_line_to_width, disp_w, truncate_label};
use super::member::*;
use jcode_tui_style::color::rgb;
use ratatui::prelude::*;

/// Render stable, one-line swarm summaries beneath `swarm spawn` tool calls.
///
/// Transcript content deliberately excludes elapsed time, output tails, todos,
/// tool progress, and animated glyphs. Those fields update frequently and make
/// old chat rows move while the user is reading them. The dedicated live swarm
/// page owns the detailed, animated representation instead. Spawn-time-stable
/// metadata (model, provider/auth route) is shown since it answers "what is
/// this agent running on" without churning.
pub fn render_swarm_chat_cards(members: &[GalleryMember], width: usize) -> Vec<Line<'static>> {
    if members.is_empty() || width < 8 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for member in sort_members_for_display(members) {
        let accent = status_accent(&member.status);
        let lead = format!(
            "    {} {} ",
            member.icon.as_deref().unwrap_or("🐝"),
            card_status_glyph(&member.status)
        );
        let label = member.label.clone();

        // Stable runtime metadata (model and provider/auth route) is fixed at
        // spawn time, so it can live on the transcript card without making old
        // chat rows churn. Drop trailing pieces first when width is tight.
        let mut metadata = vec![card_status_label(&member.status).to_string()];
        if let Some(model) = member
            .model
            .as_deref()
            .filter(|model| !model.trim().is_empty())
        {
            metadata.push(format_model(model));
        }
        if let Some(route) = format_route(member.provider.as_deref(), member.auth_method.as_deref())
        {
            metadata.push(route);
        }
        let mut tail = format!(" · {}", metadata.join(" · "));
        while metadata.len() > 1 && disp_w(&lead) + disp_w(&label) + disp_w(&tail) > width {
            metadata.pop();
            tail = format!(" · {}", metadata.join(" · "));
        }

        let mut header = vec![
            Span::styled(lead.clone(), Style::default().fg(rgb(255, 200, 100))),
            Span::styled(
                label.clone(),
                Style::default().fg(accent).add_modifier(Modifier::BOLD),
            ),
        ];
        let consumed = disp_w(&lead) + disp_w(&label);
        if consumed + disp_w(&tail) <= width {
            header.push(Span::styled(tail, Style::default().fg(rgb(150, 150, 160))));
        }
        out.push(Line::from(header));
    }

    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

/// Render the selected member's detailed live card for the dedicated swarm
/// page. Active states use the animated spinner and the body includes current
/// todos/tool activity, runtime metadata, and the streamed output tail.
pub fn render_swarm_live_card(
    member: &GalleryMember,
    spinner_frame: usize,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if width < 8 || max_height == 0 {
        return Vec::new();
    }

    let accent = status_accent(&member.status);
    let mut metadata = Vec::new();
    if let Some(elapsed) = member.elapsed_secs {
        metadata.push(format_elapsed(elapsed));
    }
    if let Some(model) = member
        .model
        .as_deref()
        .filter(|model| !model.trim().is_empty())
    {
        metadata.push(format_model(model));
    }
    if let Some(route) = format_route(member.provider.as_deref(), member.auth_method.as_deref()) {
        metadata.push(route);
    }
    if let Some(effort) = member
        .effort
        .as_deref()
        .filter(|effort| !effort.trim().is_empty())
    {
        metadata.push(effort.to_string());
    }

    let lead = format!(
        "  {} {} ",
        member.icon.as_deref().unwrap_or("🐝"),
        status_glyph(&member.status, spinner_frame)
    );
    let label = member.label.clone();
    let mut tail = if metadata.is_empty() {
        String::new()
    } else {
        format!(" · {}", metadata.join(" · "))
    };
    while metadata.len() > 1 && disp_w(&lead) + disp_w(&label) + disp_w(&tail) > width {
        metadata.pop();
        tail = format!(" · {}", metadata.join(" · "));
    }

    let mut header = vec![
        Span::styled(lead.clone(), Style::default().fg(rgb(255, 200, 100))),
        Span::styled(
            label.clone(),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
    ];
    let consumed = disp_w(&lead) + disp_w(&label);
    if consumed + disp_w(&tail) <= width {
        header.push(Span::styled(tail, Style::default().fg(rgb(150, 150, 160))));
    }

    let mut out = vec![Line::from(header)];
    let body_budget = max_height.saturating_sub(1);
    if body_budget > 0 {
        out.extend(hovered_detail_body(member, None, width, body_budget, false));
    }
    out.truncate(max_height);
    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

/// Render the expanded detail viewport for the hovered agent in the focused
/// strip: a header, a tail of the agent's live transcript, and its todo list.
///
/// Layout (at most `budget` lines, fewer when there is less content):
/// ```text
///    ⠙ researcher · thinking · 12s
///    │ Editing crates/jcode-tui/src/tui/ui.rs
///    │   carving the gallery band off chat_area
///    ├ todos 3/9
///    │ ✓ wire the bus tap
///    │ ▸ carve the gallery band
///    │ · run the ui tests
/// ```
/// Todos get at most half the budget (they are skimmable); the transcript tail
/// takes the rest. Every line is truncated to `width`.
pub(super) fn render_hovered_detail(
    m: &GalleryMember,
    spinner_frame: usize,
    width: usize,
    budget: usize,
) -> Vec<Line<'static>> {
    let accent = status_accent(&m.status);
    let dim = rgb(120, 120, 130);
    const GUTTER: &str = "   ";

    // The age hint the adapter appends ('·'-prefixed meta) moves into the header.
    let age: Option<String> = m
        .body
        .iter()
        .rev()
        .find(|l| l.trim_start().starts_with('·'))
        .map(|l| l.trim().trim_start_matches('·').trim().to_string());

    let mut out: Vec<Line<'static>> = Vec::new();

    // ---- Header ----
    let mut header: Vec<Span<'static>> = vec![
        Span::raw(GUTTER),
        Span::styled(
            format!("{} {}", status_glyph(&m.status, spinner_frame), m.label),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" · {}", m.status), Style::default().fg(dim)),
    ];
    if let Some(age) = age {
        header.push(Span::styled(format!(" · {age}"), Style::default().fg(dim)));
    }
    out.push(Line::from(header));
    out.extend(hovered_detail_body(
        m,
        Some(spinner_frame),
        width,
        budget.saturating_sub(1),
        true,
    ));
    out
}

/// The body of the hovered-agent detail viewport: a tail of the agent's live
/// transcript plus its todo list, gutter-indented, without the header row.
/// Used directly by the vertical strip (where the selected agent's row already
/// serves as the header) and by [`render_hovered_detail`].
pub(super) fn hovered_detail_body(
    m: &GalleryMember,
    spinner_frame: Option<usize>,
    width: usize,
    budget: usize,
    show_member_rail: bool,
) -> Vec<Line<'static>> {
    let dim = rgb(120, 120, 130);
    let text_fg = rgb(190, 190, 200);
    let gutter_fg = rgb(80, 80, 90);
    const GUTTER: &str = "   ";
    const BAR: &str = "│   ";

    if budget == 0 {
        return Vec::new();
    }

    let mut out: Vec<Line<'static>> = Vec::new();

    // ---- Todo card ----
    // Show a sliding window of four item names. Tool activity belongs to the
    // active item and is nested immediately below it, newest at the bottom.
    if !m.todo_items.is_empty() {
        const TODO_WINDOW: usize = 4;
        const TOOL_WINDOW: usize = 3;
        let active = m
            .todo_items
            .iter()
            .position(|t| t.status == "in_progress")
            .or_else(|| m.todo_items.iter().position(|t| t.status != "completed"))
            .unwrap_or_else(|| m.todo_items.len().saturating_sub(1));
        let shown = TODO_WINDOW.min(m.todo_items.len());
        let start = active
            .saturating_sub(1)
            .min(m.todo_items.len().saturating_sub(shown));
        let text_budget = width.saturating_sub(GUTTER.len() + BAR.len() + 2);

        for (visible_idx, (idx, todo)) in m
            .todo_items
            .iter()
            .enumerate()
            .skip(start)
            .take(shown)
            .enumerate()
        {
            if out.len() >= budget {
                break;
            }
            let (glyph, glyph_fg, emph) = match todo.status.as_str() {
                "completed" => ("✓".to_string(), rgb(100, 200, 100), false),
                "in_progress" => (
                    spinner_frame
                        .map(|frame| status_glyph("running", frame))
                        .unwrap_or("●")
                        .to_string(),
                    rgb(255, 200, 100),
                    true,
                ),
                _ => ("○".to_string(), dim, false),
            };
            let mut style = Style::default().fg(if emph { text_fg } else { dim });
            if emph {
                style = style.add_modifier(Modifier::BOLD);
            }
            let todo_rail = if !show_member_rail {
                "    "
            } else if visible_idx + 1 == shown {
                "└─  "
            } else {
                BAR
            };
            out.push(Line::from(vec![
                Span::raw(GUTTER),
                Span::styled(todo_rail, Style::default().fg(gutter_fg)),
                Span::styled(format!("{glyph} "), Style::default().fg(glyph_fg)),
                Span::styled(truncate_label(&todo.content, text_budget), style),
            ]));

            if idx == active {
                let tools: Vec<&GalleryToolIntent> = todo
                    .tool_intents
                    .iter()
                    .rev()
                    .take(TOOL_WINDOW)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let tool_count = tools.len();
                for (tool_idx, tool) in tools.into_iter().enumerate() {
                    if out.len() >= budget {
                        break;
                    }
                    let (tool_glyph, fg) = match tool.status.as_str() {
                        "running" => (
                            spinner_frame
                                .map(|frame| status_glyph("running", frame))
                                .unwrap_or("●"),
                            rgb(255, 200, 100),
                        ),
                        "error" => ("✗", rgb(230, 100, 100)),
                        _ => ("✓", rgb(100, 200, 100)),
                    };
                    let branch = if tool_idx + 1 == tool_count {
                        "└─"
                    } else {
                        "├─"
                    };
                    let mut label = format!("{} · {}", tool.tool_name, tool.intent);
                    if let Some((current, total, _)) = &tool.progress {
                        label.push_str(&format!(" · {current}/{total}"));
                    }
                    let nested_budget = width.saturating_sub(GUTTER.len() + BAR.len() + 7);
                    out.push(Line::from(vec![
                        Span::raw(GUTTER),
                        Span::styled(
                            if show_member_rail {
                                "│     "
                            } else {
                                "      "
                            },
                            Style::default().fg(gutter_fg),
                        ),
                        Span::styled(format!("{branch} "), Style::default().fg(gutter_fg)),
                        Span::styled(format!("{tool_glyph} "), Style::default().fg(fg)),
                        Span::styled(
                            truncate_label(&label, nested_budget),
                            Style::default().fg(rgb(155, 155, 165)),
                        ),
                    ]));
                }
            }
        }
        return out;
    }

    // No todos yet: retain the live transcript fallback.
    let transcript: Vec<&str> = m
        .body
        .iter()
        .map(|l| l.as_str())
        .filter(|l| !l.trim_start().starts_with('·'))
        .collect();
    let text_budget = width.saturating_sub(GUTTER.len() + BAR.len());
    let shown: Vec<&str> = transcript
        .iter()
        .copied()
        .rev()
        .take(budget)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if shown.iter().all(|l| l.trim().is_empty()) {
        out.push(Line::from(vec![
            Span::raw(GUTTER),
            Span::styled(
                if show_member_rail { BAR } else { "    " },
                Style::default().fg(gutter_fg),
            ),
            Span::styled(format!("[{}]", m.status), Style::default().fg(dim)),
        ]));
    } else {
        for line in shown {
            out.push(Line::from(vec![
                Span::raw(GUTTER),
                Span::styled(
                    if show_member_rail { BAR } else { "    " },
                    Style::default().fg(gutter_fg),
                ),
                Span::styled(
                    truncate_label(line, text_budget),
                    Style::default().fg(text_fg),
                ),
            ]));
        }
    }

    out
}
