// Purpose: Select and persist decisions and derive review fields from structured request context.
// Invariants: Remove a request and update totals only after saving succeeds. Stop bulk decisions on the first failure.
// Outbound module/file tree:
// crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui-permissions/src/driver.rs
// ├── crates/jcode-tui-permissions/src/render.rs
// ├── external: chrono [runtime]
// ├── external: ratatui [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui-permissions/src/driver.rs
// ├── crates/jcode-tui-permissions/src/render.rs
// └── crates/jcode-tui/src/tui/mod.rs
#![deny(unsafe_code)]
mod driver;
mod render;
pub use driver::run_permissions;

use chrono::Utc;
use jcode_base::safety::{self, PermissionRequest, Urgency};
use jcode_core::util::truncate_str;
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::{Map, Value};

struct PermissionsApp {
    requests: Vec<PermissionRequest>,
    selected: usize,
    approved_count: usize,
    denied_count: usize,
    deny_input: Option<String>,
    save_error: Option<String>,
    done: bool,
}

impl PermissionsApp {
    fn new(requests: Vec<PermissionRequest>) -> Self {
        Self {
            requests,
            selected: 0,
            approved_count: 0,
            denied_count: 0,
            deny_input: None,
            save_error: None,
            done: false,
        }
    }

    fn selected_request(&self) -> Option<&PermissionRequest> {
        self.requests.get(self.selected)
    }

    fn next(&mut self) {
        self.save_error = None;
        if !self.requests.is_empty() {
            self.selected = (self.selected + 1).min(self.requests.len() - 1);
        }
    }

    fn previous(&mut self) {
        self.save_error = None;
        self.selected = self.selected.saturating_sub(1);
    }

    fn decide_selected(&mut self, approved: bool) {
        let Some(req) = self.selected_request() else {
            return;
        };
        let reason = self.deny_input.clone().filter(|text| !text.is_empty());
        if let Err(error) =
            safety::record_permission_via_file(&req.id, approved, "permissions_tui", reason)
        {
            self.save_error = Some(format!("Decision not saved: {error}"));
            return;
        }

        self.save_error = None;
        self.deny_input = None;
        self.requests.remove(self.selected);
        if approved {
            self.approved_count += 1;
        } else {
            self.denied_count += 1;
        }
        self.selected = self.selected.min(self.requests.len().saturating_sub(1));
        self.done = self.requests.is_empty();
    }

    fn decide_all(&mut self, approved: bool) {
        self.selected = 0;
        while !self.requests.is_empty() {
            self.decide_selected(approved);
            if self.save_error.is_some() {
                break;
            }
        }
    }
}

#[derive(Default)]
struct PermissionReview {
    summary: String,
    why_permission_needed: String,
    current_activity: Option<String>,
    expected_outcome: Option<String>,
    impact: Option<String>,
    rollback_plan: Option<String>,
    planned_steps: Vec<String>,
    files: Vec<String>,
    commands: Vec<String>,
    risks: Vec<String>,
}

fn extract_permission_review(req: &PermissionRequest) -> PermissionReview {
    let root = req.context.as_ref().and_then(Value::as_object);
    let review = root
        .and_then(|m| m.get("review"))
        .and_then(Value::as_object);
    let details = root
        .and_then(|m| m.get("details"))
        .and_then(Value::as_object);

    let summary = pick_context_string(review, details, root, &["summary", "what"])
        .unwrap_or_else(|| req.description.clone());
    let why_permission_needed = pick_context_string(
        review,
        details,
        root,
        &[
            "why_permission_needed",
            "why",
            "reason",
            "rationale",
            "justification",
        ],
    )
    .unwrap_or_else(|| req.rationale.clone());

    PermissionReview {
        summary,
        why_permission_needed,
        current_activity: pick_context_string(
            review,
            details,
            root,
            &["current_activity", "activity", "task", "current_task"],
        ),
        expected_outcome: pick_context_string(
            review,
            details,
            root,
            &["expected_outcome", "outcome", "success_criteria", "success"],
        ),
        impact: pick_context_string(review, details, root, &["impact", "user_impact"]),
        rollback_plan: pick_context_string(review, details, root, &["rollback_plan", "rollback"]),
        planned_steps: pick_context_list(
            review,
            details,
            root,
            &["planned_steps", "steps", "plan", "checklist"],
        ),
        files: pick_context_list(
            review,
            details,
            root,
            &["files", "file_paths", "planned_files"],
        ),
        commands: pick_context_list(review, details, root, &["commands", "planned_commands"]),
        risks: pick_context_list(review, details, root, &["risks", "risk", "safety_risks"]),
    }
}

fn context_string(map: Option<&Map<String, Value>>, keys: &[&str]) -> Option<String> {
    let map = map?;
    keys.iter().find_map(|key| {
        map.get(*key).and_then(|value| {
            value.as_str().and_then(|s| {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            })
        })
    })
}

fn context_list(map: Option<&Map<String, Value>>, keys: &[&str]) -> Option<Vec<String>> {
    let map = map?;
    for key in keys {
        let Some(value) = map.get(*key) else {
            continue;
        };
        if let Some(items) = value.as_array() {
            let list: Vec<String> = items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if !list.is_empty() {
                return Some(list);
            }
        } else if let Some(single) = value.as_str() {
            let trimmed = single.trim();
            if !trimmed.is_empty() {
                return Some(vec![trimmed.to_string()]);
            }
        }
    }
    None
}

fn pick_context_string(
    review: Option<&Map<String, Value>>,
    details: Option<&Map<String, Value>>,
    root: Option<&Map<String, Value>>,
    keys: &[&str],
) -> Option<String> {
    context_string(review, keys)
        .or_else(|| context_string(details, keys))
        .or_else(|| context_string(root, keys))
}

fn pick_context_list(
    review: Option<&Map<String, Value>>,
    details: Option<&Map<String, Value>>,
    root: Option<&Map<String, Value>>,
    keys: &[&str],
) -> Vec<String> {
    context_list(review, keys)
        .or_else(|| context_list(details, keys))
        .or_else(|| context_list(root, keys))
        .unwrap_or_default()
}

fn summarize_list(items: &[String], separator: &str, max_items: usize) -> String {
    if items.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = items.iter().take(max_items).map(|s| s.as_str()).collect();
    let mut text = shown.join(separator);
    if items.len() > max_items {
        text.push_str(&format!(" (+{} more)", items.len() - max_items));
    }
    text
}

fn wrap_by_chars(text: &str, width: usize) -> Vec<String> {
    if text.is_empty() || width == 0 {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let end = (i + width).min(chars.len());
        out.push(chars[i..end].iter().collect());
        i = end;
    }
    out
}

fn push_wrapped_field(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    area_width: u16,
    label_style: Style,
    value_style: Style,
) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }

    let label_width = label.chars().count();
    let first_width = area_width.saturating_sub(label_width as u16).max(1) as usize;
    let continued_width = area_width.saturating_sub(1).max(1) as usize;

    let mut chunks = wrap_by_chars(value, first_width);
    if chunks.is_empty() {
        return;
    }

    lines.push(Line::from(vec![
        Span::styled(label.to_string(), label_style),
        Span::styled(chunks.remove(0), value_style),
    ]));

    if chunks.is_empty() {
        return;
    }

    let indent = " ".repeat(label_width);
    for chunk in chunks {
        for wrapped in wrap_by_chars(&chunk, continued_width) {
            lines.push(Line::from(vec![
                Span::raw(indent.clone()),
                Span::styled(wrapped, value_style),
            ]));
        }
    }
}

fn format_age(duration: chrono::Duration) -> String {
    let secs = duration.num_seconds();
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3600 {
        let mins = secs / 60;
        format!("{} min{} ago", mins, if mins == 1 { "" } else { "s" })
    } else if secs < 86400 {
        let hours = secs / 3600;
        format!("{} hour{} ago", hours, if hours == 1 { "" } else { "s" })
    } else {
        let days = secs / 86400;
        format!("{} day{} ago", days, if days == 1 { "" } else { "s" })
    }
}

fn truncate(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else if max_len > 3 {
        format!("{}…", truncate_str(s, max_len - 1))
    } else {
        truncate_str(s, max_len).to_string()
    }
}

#[cfg(test)]
#[test]
fn failed_decisions_stay_pending() {
    let _home = jcode_base::storage::pin_jcode_dir_to(std::env::current_exe().unwrap());
    let request = PermissionRequest {
        id: "first".into(),
        action: "test".into(),
        description: String::new(),
        rationale: String::new(),
        urgency: Urgency::Normal,
        wait: false,
        created_at: Utc::now(),
        context: None,
    };
    let mut second = request.clone();
    second.id = "second".into();
    let mut app = PermissionsApp::new(vec![request, second]);
    app.next();
    app.decide_selected(true);
    assert_eq!(app.requests.len(), 2);
    assert_eq!(app.selected_request().unwrap().id, "second");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(22, 20)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Decision not saved:…"), "{screen}");

    app.decide_all(false);
    assert_eq!(app.selected_request().unwrap().id, "first");
    app.deny_input = Some("try later".into());
    app.decide_selected(false);
    assert_eq!(app.deny_input.as_deref(), Some("try later"));
    assert_eq!(app.requests.len(), 2);
    assert_eq!((app.approved_count, app.denied_count), (0, 0));
    assert!(!app.done);
}
