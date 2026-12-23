// Purpose: Render the activity totals of the usage report.
// Invariants: Keep label and value pairs together when the row wraps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/usage_activity.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_card_layout.rs
// └── crates/jcode-tui/src/tui/ui_messages/usage_report.rs
use super::*;

/// Adapt the recorded-usage summary without changing its plain-text consumers.
pub(super) fn activity_summary_lines(
    today: &str,
    lifetime: &str,
    width: usize,
) -> Vec<Line<'static>> {
    let label = Style::default().fg(rgb(LABEL_STYLE.0, LABEL_STYLE.1, LABEL_STYLE.2));
    let value = Style::default().fg(rgb(VALUE_STYLE.0, VALUE_STYLE.1, VALUE_STYLE.2));
    let cached = usage_utilization_style(0.0);
    let parse = |text: &str| {
        let mut cells = vec!["—".to_string(); 5];
        if text.starts_with("Usage unavailable") {
            cells[3] = "Unavailable".into();
            return (cells, vec![text.to_owned()]);
        }
        let mut notes = Vec::new();
        for part in text.split(" · ") {
            let field = [
                (" in", 0),
                (" cached", 1),
                (" out", 2),
                (" cache creation", 4),
            ]
            .into_iter()
            .find_map(|(suffix, index)| part.strip_suffix(suffix).map(|s| (index, s)));
            if let Some((index, number)) = field {
                let compact = [
                    ("Quint", "E"),
                    ("Quad", "P"),
                    ("Tril", "T"),
                    ("Bil", "B"),
                    ("Mil", "M"),
                ]
                .into_iter()
                .find_map(|(suffix, unit)| {
                    number.strip_suffix(suffix).map(|n| {
                        n.trim()
                            .parse::<f64>()
                            .map(|n| format!("{n:.2}{unit}"))
                            .unwrap_or_else(|_| number.to_string())
                    })
                })
                .unwrap_or_else(|| number.to_string());
                cells[index] = compact;
            } else if part.contains("cost") || part.contains(" est.") {
                let (estimate, rest) = part.split_once(" est.").unwrap_or(("Unknown", part));
                let estimate = estimate
                    .strip_prefix('$')
                    .and_then(|s| s.split_once('.'))
                    .filter(|(whole, _)| whole.bytes().all(|b| b.is_ascii_digit()))
                    .map(|(whole, cents)| {
                        let mut grouped = String::from("$");
                        for (index, ch) in whole.chars().enumerate() {
                            if index > 0 && (whole.len() - index) % 3 == 0 {
                                grouped.push(',');
                            }
                            grouped.push(ch);
                        }
                        format!("{grouped}.{cents}")
                    })
                    .unwrap_or_else(|| estimate.to_string());
                cells[3] = if rest.is_empty() {
                    estimate
                } else {
                    format!("{estimate}*")
                };
                if !rest.is_empty() {
                    notes.push(rest.trim_start_matches(" + ").to_string());
                }
            } else if part != "No recorded usage" {
                notes.push(part.to_string());
            }
        }
        (cells, notes)
    };
    let (today_cells, today_notes) = parse(today);
    let (lifetime_cells, lifetime_notes) = parse(lifetime);
    let labels = [
        "Input",
        "Cached",
        "Output",
        "Est. API value",
        "Cache creation",
    ];
    let key_width = 14;
    let today_width = today_cells
        .iter()
        .map(|s| s.width())
        .max()
        .unwrap_or(0)
        .max(5);
    let lifetime_width = lifetime_cells
        .iter()
        .map(|s| s.width())
        .max()
        .unwrap_or(0)
        .max(8);
    let empty = |cells: &[String]| cells.iter().all(|s| s == "—");
    let inline = key_width + 4 + today_width + lifetime_width <= width
        && !(empty(&today_cells) && empty(&lifetime_cells));
    let wrapped = |text: &str, style: Style| {
        wrap_words(text, width)
            .into_iter()
            .map(move |s| Line::from(Span::styled(s, style)))
    };
    let mut lines = Vec::new();
    if inline {
        lines.push(Line::from(vec![
            Span::styled(format!("{:<key_width$}  ", "Jcode usage"), value.bold()),
            Span::styled(
                format!("{:>today_width$}  {:>lifetime_width$}", "Today", "Lifetime"),
                label,
            ),
        ]));
        for (index, name) in labels.iter().enumerate() {
            if index == 4 && today_cells[index] == "—" && lifetime_cells[index] == "—" {
                continue;
            }
            lines.push(Line::from(vec![
                Span::styled(format!("{name:<key_width$}  "), label),
                Span::styled(
                    format!(
                        "{:>today_width$}  {:>lifetime_width$}",
                        today_cells[index], lifetime_cells[index]
                    ),
                    if index == 1 { cached } else { value },
                ),
            ]));
        }
        for (period, cells) in [("Today", &today_cells), ("Lifetime", &lifetime_cells)] {
            if empty(cells) {
                lines.extend(wrapped(&format!("{period}: No recorded usage"), label));
            }
        }
    } else {
        lines.extend(wrapped("Jcode usage", value.bold()));
        for (period, cells) in [("Today", &today_cells), ("Lifetime", &lifetime_cells)] {
            lines.extend(wrapped(period, label.bold()));
            if empty(cells) {
                lines.extend(wrapped("No recorded usage", label));
                continue;
            }
            for (index, name) in labels.iter().enumerate() {
                if index == 4 && cells[index] == "—" {
                    continue;
                }
                let style = if index == 1 { cached } else { value };
                if name.width() + cells[index].width() + 2 <= width {
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!(
                                "{name}{}",
                                " ".repeat(width - name.width() - cells[index].width())
                            ),
                            label,
                        ),
                        Span::styled(cells[index].clone(), style),
                    ]));
                } else {
                    lines.extend(wrapped(name, label));
                    lines.extend(wrapped(&cells[index], style));
                }
            }
        }
    }
    let mut notes = Vec::new();
    for (period, entries) in [("Today", today_notes), ("Lifetime", lifetime_notes)] {
        for note in entries {
            notes.push(if note.starts_with("since ") {
                note
            } else {
                format!("{period}: {note}")
            });
        }
    }
    if [1, 4]
        .into_iter()
        .any(|i| today_cells[i] != "—" || lifetime_cells[i] != "—")
    {
        notes.push("Input includes cache reads and writes.".into());
    }
    notes.push("Jcode only · API-equivalent value, not a bill · today from local midnight".into());
    for note in notes {
        lines.extend(wrapped(&note, Style::default().fg(dim_color())));
    }
    lines
}
