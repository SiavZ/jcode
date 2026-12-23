// Purpose: Render swarm strips, transcript cards, inline panels and the dedicated ownership tree with selected agent details.
// Invariants: Use display order for selection and badges. Track visited sessions to bound cycles and clamp styled tree rows by display width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery_tests.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/transcript_pane.rs
pub(crate) use super::swarm_members::members_to_gallery;
use super::swarm_members::{member_icon, member_label};
use crate::protocol::SwarmMemberStatus;
use jcode_tui_core::keybind::alt_chord_lower;
use jcode_tui_render::swarm_gallery::{
    GalleryMember, display_order, is_active_status, render_gallery, render_swarm_live_card,
    render_swarm_panel, status_accent, status_glyph,
};
use ratatui::prelude::*;
use std::collections::{HashMap, HashSet};

pub(crate) fn render_agent_footer_rows(
    members: &[SwarmMemberStatus],
    width: usize,
    spinner_frame: usize,
) -> Vec<Line<'static>> {
    jcode_tui_render::swarm_gallery::render_swarm_strip_vertical(
        &badged_gallery(members),
        0,
        false,
        &[],
        None,
        spinner_frame,
        width,
        members.len(),
        members.len(),
    )
}

/// Add display-order badges without changing the sort keys used by pop-out.
fn badged_gallery(members: &[SwarmMemberStatus]) -> Vec<GalleryMember> {
    let mut gallery = members_to_gallery(members);
    for (index, member_index) in display_order(&gallery).into_iter().take(10).enumerate() {
        let badge = format!("[{}]", alt_chord_lower(&((index + 1) % 10).to_string()));
        let member = &mut gallery[member_index];
        member.label = format!("{badge} {}", member.label);
        // Compact vertical rows use the icon instead of the label as identity.
        if let Some(icon) = &mut member.icon {
            *icon = format!("{badge} {icon}");
        }
    }
    gallery
}

/// Render expanded member cards for insertion directly beneath a swarm tool
/// call in the transcript.
pub(crate) fn render_swarm_chat_card_lines(
    members: &[SwarmMemberStatus],
    width: usize,
) -> Vec<Line<'static>> {
    let mut gallery_members = members_to_gallery(members);
    for (gallery, member) in gallery_members.iter_mut().zip(members) {
        if let Some(label) = member
            .task_label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
        {
            // Transcript cards belong to the spawn call, so the user-provided
            // spawn label is the useful primary identity. The generated animal
            // name remains represented by the session icon and is still used by
            // the persistent swarm gallery/panel.
            gallery.label = label.to_string();
        }
    }
    jcode_tui_render::swarm_gallery::render_swarm_chat_cards(&gallery_members, width)
}

#[derive(Clone)]
struct SwarmTreeRow<'a> {
    member: &'a SwarmMemberStatus,
    depth: usize,
    is_last: bool,
    ancestor_is_last: Vec<bool>,
}

/// Render the dedicated live swarm page. The upper section is a nested,
/// ownership-aware tree of every managed agent with animated status glyphs.
/// The lower section is the selected agent's detailed live card.
pub(crate) fn render_swarm_page_lines(
    members: &[SwarmMemberStatus],
    selected: usize,
    spinner_frame: usize,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() || width < 8 || max_height == 0 {
        return Vec::new();
    }

    let gallery = members_to_gallery(members);
    let display = display_order(&gallery);
    let selected = selected.min(display.len().saturating_sub(1));
    let selected_member_index = display[selected];
    let selected_id = members[selected_member_index].session_id.as_str();
    let tree = swarm_tree_rows(members, &display);
    let selected_tree_index = tree
        .iter()
        .position(|row| row.member.session_id == selected_id)
        .unwrap_or(0);
    let active = members
        .iter()
        .filter(|member| is_active_status(&member.status))
        .count();

    let mut out = vec![Line::from(vec![
        Span::styled("🐝 ", Style::default().fg(Color::Rgb(255, 200, 100))),
        Span::styled(
            "swarm",
            Style::default().fg(Color::Rgb(230, 230, 240)).bold(),
        ),
        Span::styled(
            format!(
                " · {} agent{} · {active} active",
                members.len(),
                if members.len() == 1 { "" } else { "s" }
            ),
            Style::default().fg(Color::Rgb(150, 150, 160)),
        ),
    ])];
    if max_height > 1 {
        out.push(Line::from(Span::styled(
            format!(
                "{} chat  ·  {} select  ·  {} enter  ·  {} pop out  ·  {} open all  ·  {} prompt  ·  esc chat",
                alt_chord_lower("n"),
                alt_chord_lower("↑/↓"),
                alt_chord_lower("enter"),
                alt_chord_lower("o"),
                alt_chord_lower("p"),
                alt_chord_lower("shift+p"),
            ),
            Style::default().fg(Color::Rgb(105, 105, 120)),
        )));
    }

    let detail_reserve = if max_height >= 12 { 6 } else { 0 };
    let list_budget = max_height
        .saturating_sub(out.len())
        .saturating_sub(detail_reserve)
        .saturating_sub(1)
        .max(1);
    let first = if tree.len() <= list_budget {
        0
    } else {
        selected_tree_index
            .saturating_sub(list_budget / 2)
            .min(tree.len().saturating_sub(list_budget))
    };
    for row in tree.iter().skip(first).take(list_budget) {
        out.push(render_swarm_tree_row(
            row,
            row.member.session_id == selected_id,
            spinner_frame,
            width,
            display
                .iter()
                .position(|&i| members[i].session_id == row.member.session_id),
        ));
    }

    let remaining = max_height.saturating_sub(out.len());
    if remaining >= 3 {
        out.push(Line::from(Span::styled(
            "─".repeat(width),
            Style::default().fg(Color::Rgb(60, 60, 72)),
        )));
        let mut selected_gallery = gallery[selected_member_index].clone();
        if let Some(task) = selected_gallery
            .task
            .as_deref()
            .map(str::trim)
            .filter(|task| !task.is_empty())
            && task != selected_gallery.label
        {
            selected_gallery.label = format!("{} · {task}", selected_gallery.label);
        }
        out.extend(render_swarm_live_card(
            &selected_gallery,
            spinner_frame,
            width,
            max_height.saturating_sub(out.len()),
        ));
    }

    out.truncate(max_height);
    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

fn swarm_tree_rows<'a>(
    members: &'a [SwarmMemberStatus],
    display: &[usize],
) -> Vec<SwarmTreeRow<'a>> {
    let rank: HashMap<&str, usize> = display
        .iter()
        .enumerate()
        .map(|(rank, &index)| (members[index].session_id.as_str(), rank))
        .collect();
    let ids: HashSet<&str> = members
        .iter()
        .map(|member| member.session_id.as_str())
        .collect();
    let mut children: HashMap<&str, Vec<&SwarmMemberStatus>> = HashMap::new();
    for member in members {
        if let Some(parent) = member.report_back_to_session_id.as_deref()
            && ids.contains(parent)
        {
            children.entry(parent).or_default().push(member);
        }
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|member| {
            rank.get(member.session_id.as_str())
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    let mut roots: Vec<_> = members
        .iter()
        .filter(|member| {
            member
                .report_back_to_session_id
                .as_deref()
                .is_none_or(|parent| !ids.contains(parent))
        })
        .collect();
    roots.sort_by_key(|member| {
        rank.get(member.session_id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });

    let mut rows = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    for root in roots {
        append_swarm_tree_rows(root, 0, true, &children, &mut visited, &mut rows, &[]);
    }
    // Corrupt/cyclic parent edges should not make agents disappear. Append any
    // unvisited component as another root in stable display order.
    for &index in display {
        let member = &members[index];
        if !visited.contains(member.session_id.as_str()) {
            append_swarm_tree_rows(member, 0, true, &children, &mut visited, &mut rows, &[]);
        }
    }
    rows
}

fn append_swarm_tree_rows<'a>(
    member: &'a SwarmMemberStatus,
    depth: usize,
    is_last: bool,
    children: &HashMap<&'a str, Vec<&'a SwarmMemberStatus>>,
    visited: &mut HashSet<&'a str>,
    rows: &mut Vec<SwarmTreeRow<'a>>,
    ancestor_is_last: &[bool],
) {
    if !visited.insert(member.session_id.as_str()) {
        return;
    }
    rows.push(SwarmTreeRow {
        member,
        depth,
        is_last,
        ancestor_is_last: ancestor_is_last.to_vec(),
    });

    let Some(member_children) = children.get(member.session_id.as_str()) else {
        return;
    };
    let mut next_ancestors = ancestor_is_last.to_vec();
    next_ancestors.push(is_last);
    for (index, child) in member_children.iter().enumerate() {
        append_swarm_tree_rows(
            child,
            depth + 1,
            index + 1 == member_children.len(),
            children,
            visited,
            rows,
            &next_ancestors,
        );
    }
}

fn render_swarm_tree_row(
    row: &SwarmTreeRow<'_>,
    selected: bool,
    spinner_frame: usize,
    width: usize,
    shortcut_index: Option<usize>,
) -> Line<'static> {
    let member = row.member;
    let mut prefix = String::new();
    if row.depth > 0 {
        for &ancestor_last in row
            .ancestor_is_last
            .iter()
            .take(row.depth.saturating_sub(1))
        {
            prefix.push_str(if ancestor_last { "   " } else { "│  " });
        }
        prefix.push_str(if row.is_last { "└─ " } else { "├─ " });
    }
    let label = match shortcut_index.filter(|&i| i < 10) {
        Some(i) => format!(
            "[{}] {}",
            alt_chord_lower(&((i + 1) % 10).to_string()),
            member_label(member)
        ),
        None => member_label(member),
    };
    let icon = member_icon(member).unwrap_or_else(|| "🐝".to_string());
    let mut spans = vec![
        Span::styled(
            if selected { "▸ " } else { "  " },
            Style::default().fg(Color::Rgb(255, 200, 100)),
        ),
        Span::styled(prefix, Style::default().fg(Color::Rgb(75, 75, 88))),
        Span::styled(
            format!("{icon} "),
            Style::default().fg(Color::Rgb(255, 200, 100)),
        ),
        Span::styled(
            format!("{} ", status_glyph(&member.status, spinner_frame)),
            Style::default().fg(status_accent(&member.status)),
        ),
        Span::styled(
            label,
            Style::default()
                .fg(status_accent(&member.status))
                .add_modifier(if selected {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
    ];
    if let Some(task) = member
        .task_label
        .as_deref()
        .map(str::trim)
        .filter(|task| !task.is_empty())
    {
        spans.push(Span::styled(
            format!(" · {task}"),
            Style::default().fg(Color::Rgb(145, 145, 158)),
        ));
    }
    if let Some((done, total)) = member.todo_progress {
        spans.push(Span::styled(
            format!("  {done}/{total}"),
            Style::default().fg(Color::Rgb(105, 105, 120)),
        ));
    }
    let mut line = Line::from(spans);
    clamp_line_to_width(&mut line, width);
    line
}

fn clamp_line_to_width(line: &mut Line<'static>, width: usize) {
    let mut remaining = width;
    let mut spans = Vec::with_capacity(line.spans.len());
    for span in line.spans.drain(..) {
        if remaining == 0 {
            break;
        }
        let span_width = unicode_width::UnicodeWidthStr::width(span.content.as_ref());
        if span_width <= remaining {
            remaining -= span_width;
            spans.push(span);
            continue;
        }
        let mut text = String::new();
        for ch in span.content.chars() {
            let char_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if char_width > remaining {
                break;
            }
            remaining -= char_width;
            text.push(ch);
        }
        if !text.is_empty() {
            spans.push(Span::styled(text, span.style));
        }
        break;
    }
    line.spans = spans;
}

/// Render the inline swarm gallery for the given members into `area`-width lines.
#[allow(dead_code)]
pub(crate) fn render_swarm_gallery_lines(
    members: &[SwarmMemberStatus],
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() {
        return Vec::new();
    }
    render_gallery(&badged_gallery(members), width, max_height)
}

/// Render the list+detail swarm panel: a compact list of managed agents plus a
/// detail viewport for the `selected` one. `focused` adds an interaction hint.
#[allow(dead_code)]
pub(crate) fn render_swarm_panel_lines(
    members: &[SwarmMemberStatus],
    selected: usize,
    focused: bool,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() {
        return Vec::new();
    }
    render_swarm_panel(
        &badged_gallery(members),
        selected,
        focused,
        width,
        max_height,
    )
}

/// Session ids of `members` in the same order the panel/gallery displays them
/// (coordinator first, then worktree manager, then by session id). Lets the TUI
/// map a selected panel index back to a concrete session for pop-out.
///
/// Delegates to the renderer's [`display_order`] on the exact same
/// [`GalleryMember`] conversion used for rendering, so the pop-out index can
/// never drift from what is on screen.
pub(crate) fn members_display_order(members: &[SwarmMemberStatus]) -> Vec<String> {
    display_order(&members_to_gallery(members))
        .into_iter()
        .map(|i| members[i].session_id.clone())
        .collect()
}

#[cfg(test)]
#[path = "info_widget_swarm_gallery_tests.rs"]
mod tests;
