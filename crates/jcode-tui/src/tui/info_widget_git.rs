// Purpose: Measure and draw dirty paths, line counts and independent local and remote repository states.
// Invariants: Bound displayed paths and explain the agent marker only for visible edits. Include both repository headings when measuring dual snapshots.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// └── crates/jcode-tui/src/tui/info_widget_selection.rs
//! Changes widget: the detail layer behind the status line's git segment.
//!
//! The overscroll status line already owns the branch and the dirty/ahead
//! counts (`main ~3 ?2 ↑1`). This widget never repeats those. It answers the
//! follow-up question instead: *which* files are dirty.

use super::edited_paths::is_agent_edited;
use super::frame::{self, Framed};
use super::text::clip;
use super::{DirtyFile, GitInfo, InfoWidgetData};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Maximum file rows before collapsing the rest into a `+N more` row.
pub(super) const CHANGES_MAX_FILES: usize = 5;

/// Color of the agent-edit marker, shared by the rows and the legend.
pub(super) const AGENT_DOT_COLOR: (u8, u8, u8) = (186, 139, 255);

/// Border legend explaining the agent marker, shown only when at least one
/// visible row carries it so it never labels something absent.
pub(super) fn changes_legend(data: &InfoWidgetData, inner_height: u16) -> Option<Line<'static>> {
    if data.dual_git_info.is_some() {
        return None;
    }
    let info = data.git_info.as_ref()?;
    let rows = (inner_height as usize).min(CHANGES_MAX_FILES);
    let root = info.repo_root.as_deref();
    let any = info
        .dirty_files
        .iter()
        .take(rows)
        .any(|f| is_agent_edited(root, &f.path, &data.agent_edited));
    any.then(|| {
        let (r, g, b) = AGENT_DOT_COLOR;
        Line::from(vec![
            Span::styled("●", Style::default().fg(rgb(r, g, b))),
            Span::styled(" agent", Style::default().fg(rgb(130, 130, 145))),
        ])
    })
}

/// Whether the Changes widget has anything to show. A clean tree (or one that
/// is only ahead/behind) has no file detail, and the status line already
/// covers ahead/behind.
pub(super) fn changes_has_data(info: &GitInfo) -> bool {
    !info.dirty_files.is_empty()
}

/// Content rows the Changes widget renders, mirroring [`render_git_widget`].
pub(super) fn changes_height(info: &GitInfo) -> u16 {
    if !changes_has_data(info) {
        return 0;
    }
    // Overview section: up to CHANGES_MAX_FILES rows, the last of which
    // becomes `+N more` when files overflow.
    let total = info.dirty_total.max(info.dirty_files.len());
    let shown = info.dirty_files.len().min(CHANGES_MAX_FILES);
    if total > shown {
        CHANGES_MAX_FILES.min(shown + 1) as u16
    } else {
        shown as u16
    }
}

/// Standalone Changes widget. Border layout: `Changes` top-left, all-file
/// `+410 −96` totals top-right, `+N more` bottom-left, agent legend
/// bottom-right. Every body row is a file. The dirty-file count stays on the
/// status line.
pub(super) fn render_changes_framed(data: &InfoWidgetData, inner: Rect) -> Framed {
    if let Some(dual) = &data.dual_git_info {
        let source = if dual.local_is_source {
            "local → cloud"
        } else {
            "local not source"
        };
        return Framed::body(render_git_widget(data, inner))
            .title(frame::label("Repositories"))
            .footer(frame::dim(source));
    }
    let Some(info) = &data.git_info else {
        return Framed::default();
    };
    if !changes_has_data(info) {
        return Framed::default();
    }
    let total = info.dirty_total.max(info.dirty_files.len());
    let max_files = (inner.height as usize).min(CHANGES_MAX_FILES);
    let lines = changes_file_lines(data, info, max_files, inner.width as usize);
    let hidden = total.saturating_sub(lines.len());

    let mut framed = Framed::body(lines).title(frame::label("Changes"));
    if info.added_total + info.removed_total > 0 {
        framed = framed.title_right(Line::from(vec![
            Span::styled(
                format!("+{}", info.added_total),
                Style::default().fg(rgb(90, 170, 100)),
            ),
            Span::styled(
                format!(" −{}", info.removed_total),
                Style::default().fg(rgb(200, 100, 95)),
            ),
        ]));
    }
    if hidden > 0 {
        framed = framed.footer(frame::more(hidden));
    } else {
        let directories: std::collections::HashSet<_> = info
            .dirty_files
            .iter()
            .flat_map(|f| f.path.split(" -> "))
            .map(|path| {
                std::path::Path::new(path.trim_matches('"'))
                    .parent()
                    .unwrap_or(std::path::Path::new(""))
            })
            .collect();
        let count = directories.len();
        framed = framed.footer(frame::dim(format!(
            "{count} {}",
            if count == 1 { "dir" } else { "dirs" }
        )));
    }
    if let Some(legend) = changes_legend(data, inner.height) {
        if hidden == 0 {
            framed.footer = None;
        }
        framed = framed.footer_right(legend);
    }
    framed
}

fn changes_file_lines(
    data: &InfoWidgetData,
    info: &GitInfo,
    max_files: usize,
    w: usize,
) -> Vec<Line<'static>> {
    let shown: Vec<&DirtyFile> = info.dirty_files.iter().take(max_files).collect();
    // One shared column width for `+N −M`, so the counts line up.
    let count_w = shown
        .iter()
        .map(|f| line_counts(f).map_or(0, |(a, r)| a.chars().count() + 1 + r.chars().count()))
        .max()
        .unwrap_or(0);
    let root = info.repo_root.as_deref();
    shown
        .iter()
        .map(|file| {
            let agent = is_agent_edited(root, &file.path, &data.agent_edited);
            changes_file_line(file, agent, count_w, w)
        })
        .collect()
}

/// Overview section rows (no border of its own): files plus an inline
/// `+N more` row carrying the all-file totals.
pub(super) fn render_git_widget(data: &InfoWidgetData, inner: Rect) -> Vec<Line<'static>> {
    if let Some(dual) = &data.dual_git_info {
        return render_dual_git(data, dual, inner);
    }
    let Some(info) = &data.git_info else {
        return Vec::new();
    };
    if !changes_has_data(info) {
        return Vec::new();
    }

    let w = inner.width as usize;
    let total = info.dirty_total.max(info.dirty_files.len());
    let mut max_files = (inner.height as usize).min(CHANGES_MAX_FILES);
    if total > max_files && max_files > 0 {
        // Reserve the last row for the overflow count.
        max_files -= 1;
    }

    let mut lines = changes_file_lines(data, info, max_files, w);

    let hidden = total.saturating_sub(lines.len());
    if hidden > 0 {
        let dim = Style::default().fg(rgb(100, 100, 115));
        let mut spans = vec![Span::styled(format!("  +{hidden} more"), dim)];
        if info.added_total + info.removed_total > 0 {
            let totals = format!("+{} −{} all", info.added_total, info.removed_total);
            let used = 2 + format!("+{hidden} more").chars().count();
            let pad = w.saturating_sub(used + totals.chars().count());
            if pad >= 1 {
                spans.push(Span::raw(" ".repeat(pad)));
                spans.push(Span::styled(
                    format!("+{}", info.added_total),
                    Style::default().fg(rgb(90, 170, 100)),
                ));
                spans.push(Span::styled(
                    format!(" −{}", info.removed_total),
                    Style::default().fg(rgb(200, 100, 95)),
                ));
                spans.push(Span::styled(" all", dim));
            }
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn truncate_cells(text: &str, width: usize) -> String {
    clip(text, width)
}

fn repo_rows(state: &super::super::cloud_git::RepoState) -> u16 {
    match state {
        super::super::cloud_git::RepoState::Ready(info) => 1 + changes_height(info),
        _ => 1,
    }
}

pub(super) fn dual_git_height(dual: &super::super::cloud_git::DualGitInfo) -> u16 {
    repo_rows(&dual.cloud) + repo_rows(&dual.local)
}

fn render_dual_git(
    data: &InfoWidgetData,
    dual: &super::super::cloud_git::DualGitInfo,
    inner: Rect,
) -> Vec<Line<'static>> {
    use super::super::cloud_git::RepoState;
    // Reserve a heading for each machine before allocating file rows. A busy
    // VM must never push the local state out of the widget (or vice versa).
    let budget = inner.height.saturating_sub(2) as usize;
    let cloud_wanted = repo_rows(&dual.cloud).saturating_sub(1) as usize;
    let local_wanted = repo_rows(&dual.local).saturating_sub(1) as usize;
    let cloud_budget = cloud_wanted.min(budget.saturating_sub(local_wanted.min(budget / 2)));
    let local_budget = local_wanted.min(budget.saturating_sub(cloud_budget));
    let width = inner.width as usize;
    let safe = |text: &str| -> String {
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        truncate_cells(&text, width)
    };
    let mut lines = Vec::new();
    for (label, state, row_budget, cloud) in [
        ("Cloud VM", &dual.cloud, cloud_budget, true),
        (
            if dual.local_is_source {
                "Local"
            } else {
                "Local (launch dir)"
            },
            &dual.local,
            local_budget,
            false,
        ),
    ] {
        let summary = match state {
            RepoState::Loading => "loading…".to_string(),
            RepoState::Unavailable => "unavailable".to_string(),
            RepoState::NoRepository => "no repository".to_string(),
            RepoState::Ready(info) => {
                let counts = if info.dirty_total == 0 {
                    "clean".into()
                } else {
                    format!("~{} +{} ?{}", info.modified, info.staged, info.untracked)
                };
                if info.ahead > 0 || info.behind > 0 {
                    format!("{} {counts} ↑{} ↓{}", info.branch, info.ahead, info.behind)
                } else {
                    format!("{} {counts}", info.branch)
                }
            }
        };
        lines.push(Line::from(Span::styled(
            safe(&format!("{label}: {summary}")),
            Style::default().fg(rgb(140, 180, 255)),
        )));
        if let RepoState::Ready(info) = state {
            let overflow = info.dirty_total > row_budget;
            let shown = if overflow {
                row_budget.saturating_sub(1)
            } else {
                row_budget
            };
            for file in info.dirty_files.iter().take(shown) {
                let agent = cloud
                    && is_agent_edited(info.repo_root.as_deref(), &file.path, &data.agent_edited);
                let mut file = file.clone();
                file.path = file
                    .path
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                // Existing file rows have a three-cell prefix. Bound even
                // widths smaller than that prefix without wrapping chrome.
                file.path =
                    truncate_cells(&changes_display_path(&file.path), width.saturating_sub(3));
                if width < 3 {
                    lines.push(Line::from(safe(&file.status.to_string())));
                } else {
                    lines.push(changes_file_line(&file, agent, 0, width));
                }
            }
            if overflow && row_budget > 0 {
                lines.push(Line::from(safe(&format!(
                    "  +{} more",
                    info.dirty_total.saturating_sub(shown)
                ))));
            }
        }
    }
    lines.truncate(inner.height as usize);
    lines
}

/// `(+added, −removed)` labels, or `None` when counts are unknown (binary).
fn line_counts(file: &DirtyFile) -> Option<(String, String)> {
    let added = file.added?;
    let removed = file.removed.unwrap_or(0);
    Some((format!("+{added}"), format!("−{removed}")))
}

fn changes_file_line(file: &DirtyFile, agent: bool, count_w: usize, width: usize) -> Line<'static> {
    let (letter_color, path_color) = match file.status {
        'A' => (rgb(100, 200, 100), rgb(170, 190, 170)),
        'D' => (rgb(255, 120, 110), rgb(150, 130, 130)),
        'R' => (rgb(140, 180, 255), rgb(160, 170, 190)),
        'U' => (rgb(255, 90, 90), rgb(230, 170, 160)),
        '?' => (rgb(120, 120, 135), rgb(130, 130, 145)),
        _ => (rgb(240, 200, 80), rgb(170, 170, 180)),
    };
    // Layout: `M● name   +84 −12`. Counts are dropped before the name gets
    // unreadably short.
    const PREFIX: usize = 3; // letter + agent marker + space
    const MIN_NAME: usize = 8;
    let show_counts = count_w > 0 && width >= PREFIX + MIN_NAME + 1 + count_w;
    let name_w = if show_counts {
        width - PREFIX - 1 - count_w
    } else {
        width.saturating_sub(PREFIX)
    };
    let name = clip(&changes_display_path(&file.path), name_w);
    let name_len = unicode_width::UnicodeWidthStr::width(name.as_str());

    let mut spans = vec![
        Span::styled(
            file.status.to_string(),
            Style::default().fg(letter_color).bold(),
        ),
        if agent {
            Span::styled("●", {
                let (r, g, b) = AGENT_DOT_COLOR;
                Style::default().fg(rgb(r, g, b))
            })
        } else {
            Span::raw(" ")
        },
        Span::raw(" "),
        Span::styled(name, Style::default().fg(path_color)),
    ];
    if show_counts {
        let (a, r) = line_counts(file).unwrap_or_default();
        let this_w = if a.is_empty() {
            0
        } else {
            a.chars().count() + 1 + r.chars().count()
        };
        let pad = width.saturating_sub(PREFIX + name_len + this_w);
        spans.push(Span::raw(" ".repeat(pad)));
        if !a.is_empty() {
            spans.push(Span::styled(a, Style::default().fg(rgb(90, 170, 100))));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(r, Style::default().fg(rgb(200, 100, 95))));
        }
    }
    Line::from(spans)
}

/// Show the file name first: the tail of the path is what identifies it in a
/// narrow column. `crates/a/src/tool/mod.rs` becomes `tool/mod.rs` for
/// generic names and `turn_execution.rs` otherwise. Renames keep the target.
pub(super) fn changes_display_path(path: &str) -> String {
    let path = path.rsplit(" -> ").next().unwrap_or(path).trim_matches('"');
    let trimmed = path.trim_end_matches('/');
    let mut segments = trimmed.rsplit('/');
    let name = segments.next().unwrap_or(trimmed);
    let generic = matches!(
        name,
        "mod.rs" | "lib.rs" | "main.rs" | "index.ts" | "index.js" | "__init__.py" | "Cargo.toml"
    );
    let base = match (generic, segments.next()) {
        (true, Some(parent)) => format!("{parent}/{name}"),
        _ => name.to_string(),
    };
    if path.ends_with('/') {
        format!("{base}/")
    } else {
        base
    }
}

/// Overview rows used by the Changes section, mirroring [`render_sections`](super::content::render_sections).
pub(in crate::tui) fn changes_section_height(data: &InfoWidgetData) -> u16 {
    if let Some(dual) = &data.dual_git_info {
        return dual_git_height(dual);
    }
    data.git_info.as_ref().map(changes_height).unwrap_or(0)
}

#[cfg(test)]
#[path = "info_widget_git_tests.rs"]
mod tests;
