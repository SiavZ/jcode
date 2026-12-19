// Purpose: Build and render the cloud checklist steps and read session id arrays from cloud JSON reports.
// Invariants: Duplicate steps are skipped case-insensitively, the startup placeholder is replaced, and only an unfinished last step shows a spinner.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud/progress.rs
// └── external: serde_json [runtime]
/// Replace the startup placeholder and skip steps already shown, so host
/// preparation and the transfer that follows read as one checklist.
pub(super) fn push_cloud_step(steps: &mut Vec<String>, text: String) {
    const PLACEHOLDER: &str = "Starting cloud command";
    if steps.iter().any(|step| step.eq_ignore_ascii_case(&text)) {
        return;
    }
    if steps.len() == 1 && steps[0] == PLACEHOLDER {
        steps.clear();
    }
    steps.push(text);
}

pub(super) fn render_cloud_steps(steps: &[String], frame: usize, finished: Option<bool>) -> String {
    const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let mut lines = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let last = index + 1 == steps.len();
        let marker = if !last || finished == Some(true) {
            "✓"
        } else if finished == Some(false) {
            "✗"
        } else {
            SPINNER[frame % SPINNER.len()]
        };
        lines.push(format!("{marker} {}. {step}", index + 1));
    }
    lines.join("\n")
}

pub(super) fn report_session_ids(report: &serde_json::Value, field: &str) -> Vec<String> {
    report[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect()
}
