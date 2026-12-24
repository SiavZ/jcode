// Purpose: Track per-agent output, task state and inspection details from native CLI events.
// Invariants: Bound retained output and completed tasks while keeping agent transcripts out of the parent.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// └── crates/jcode-provider-claude-code-runtime/src/provider.rs
//! Purpose: Keep native agents inspectable without mixing their transcript into the parent.

use jcode_provider_core::ProviderTask;
use serde_json::Value;
use std::sync::Mutex;

const OUTPUT_BYTES: usize = 32 * 1024;
const COMPLETED_TASKS: usize = 10;

#[derive(Default)]
pub(crate) struct NativeTasks(Mutex<Vec<Task>>);

struct Task {
    view: ProviderTask,
    tool_use_id: String,
    in_snapshot: bool,
    partial: String,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn append(output: &mut String, text: &str) {
    output.push_str(text);
    if output.len() > OUTPUT_BYTES {
        let mut start = output.len() - OUTPUT_BYTES;
        while !output.is_char_boundary(start) {
            start += 1;
        }
        output.drain(..start);
    }
}

impl NativeTasks {
    pub(crate) fn snapshot(&self) -> Vec<ProviderTask> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .rev()
            .map(|task| {
                let mut view = task.view.clone();
                append(&mut view.output, &task.partial);
                view
            })
            .collect()
    }

    /// Whether the task `id` runs; `None` when it is not known here.
    pub(crate) fn is_running(&self, id: &str) -> Option<bool> {
        let tasks = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let task = tasks.iter().find(|task| task.view.task_id == id)?;
        Some(task.view.is_running())
    }

    pub(crate) fn stopped(&self, task_id: &str, run_id: &str) {
        if let Some(task) = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter_mut()
            .find(|task| {
                task.view.task_id == task_id && task.view.run_id == run_id && task.view.is_running()
            })
        {
            task.view.status = "stopped".into();
        }
    }

    pub(crate) fn exited(&self) {
        for task in self.0.lock().unwrap_or_else(|p| p.into_inner()).iter_mut() {
            if task.view.is_running() {
                task.view.status = "failed".into();
                append(
                    &mut task.view.output,
                    "\nClaude Code process exited before the task finished.",
                );
            }
        }
    }

    pub(crate) fn observe(&self, line: &Value) {
        let mut tasks = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if text(line, "type") == "system" {
            match text(line, "subtype") {
                "background_tasks_changed" => {
                    let Some(current) = line["tasks"].as_array() else {
                        return;
                    };
                    for task in tasks.iter_mut() {
                        if task.in_snapshot
                            && task.view.is_running()
                            && !current
                                .iter()
                                .any(|value| text(value, "task_id") == task.view.task_id)
                        {
                            task.view.status = "completed".into();
                        }
                    }
                    for value in current {
                        Self::update(&mut tasks, value, false, true);
                    }
                }
                "task_started" | "task_progress" | "task_updated" | "task_notification" => {
                    Self::update(
                        &mut tasks,
                        line,
                        text(line, "subtype") == "task_started",
                        false,
                    );
                }
                _ => {}
            }
        } else if let Some(task) = tasks.iter_mut().find(|task| {
            !task.tool_use_id.is_empty() && task.tool_use_id == text(line, "parent_tool_use_id")
        }) {
            match text(line, "type") {
                "stream_event" if text(&line["event"], "type") == "content_block_delta" => {
                    append(&mut task.partial, text(&line["event"]["delta"], "text"));
                }
                "assistant" => {
                    task.partial.clear();
                    for block in line["message"]["content"].as_array().into_iter().flatten() {
                        if let Some(value) = block["text"].as_str() {
                            append(&mut task.view.output, value);
                            append(&mut task.view.output, "\n");
                        } else if text(block, "type") == "tool_use" {
                            append(
                                &mut task.view.output,
                                &format!("Tool: {}\n", text(block, "name")),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let mut completed = tasks.iter().filter(|task| !task.view.is_running()).count();
        tasks.retain(|task| {
            if !task.view.is_running() && completed > COMPLETED_TASKS {
                completed -= 1;
                false
            } else {
                true
            }
        });
    }

    fn update(tasks: &mut Vec<Task>, line: &Value, started: bool, in_snapshot: bool) {
        let id = text(line, "task_id");
        let kind = text(line, "task_type");
        if id.is_empty()
            || (!kind.is_empty()
                && !matches!(
                    kind,
                    "local_agent" | "local_workflow" | "in_process_teammate"
                ))
        {
            return;
        }
        if kind.is_empty()
            && !started
            && !in_snapshot
            && !tasks.iter().any(|task| task.view.task_id == id)
        {
            return;
        }
        let index = tasks
            .iter()
            .position(|task| task.view.task_id == id)
            .unwrap_or_else(|| {
                tasks.push(Task {
                    view: ProviderTask {
                        task_id: id.into(),
                        run_id: String::new(),
                        description: id.into(),
                        kind: "agent".into(),
                        status: "running".into(),
                        output: String::new(),
                    },
                    tool_use_id: String::new(),
                    in_snapshot: false,
                    partial: String::new(),
                });
                tasks.len() - 1
            });
        let task = &mut tasks[index];
        let run = text(line, "run_id");
        // Claude Code explicitly orders run IDs by plain string comparison within a task.
        if !run.is_empty() && !task.view.run_id.is_empty() && run < task.view.run_id.as_str() {
            return;
        }
        if (!run.is_empty() && run != task.view.run_id)
            || (started && run.is_empty() && !task.view.is_running())
        {
            task.view.status = "running".into();
            task.view.output.clear();
            task.partial.clear();
            task.view.run_id = run.into();
            task.in_snapshot = false;
            task.tool_use_id.clear();
        }
        for (field, destination) in [
            ("description", &mut task.view.description),
            ("task_type", &mut task.view.kind),
            ("tool_use_id", &mut task.tool_use_id),
        ] {
            if !text(line, field).is_empty() {
                *destination = text(line, field).into();
            }
        }
        task.in_snapshot |= in_snapshot;
        if text(line, "subtype") == "task_notification" {
            task.view.status = match text(line, "status") {
                "failed" => "failed",
                "stopped" | "killed" => "stopped",
                _ => "completed",
            }
            .into();
            append(&mut task.view.output, &task.partial);
            task.partial.clear();
            if !text(line, "summary").is_empty() {
                append(&mut task.view.output, text(line, "summary"));
                append(&mut task.view.output, "\n");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_agents_stream_finish_resume_and_reject_late_runs() {
        let tasks = NativeTasks::default();
        tasks.observe(
            &json!({"type":"system","subtype":"task_started","task_id":"agent-a",
            "tool_use_id":"tool-a","description":"Review diff","run_id":"01"}),
        );
        tasks.observe(
            &json!({"type":"stream_event","parent_tool_use_id":"tool-a","event":{
            "type":"content_block_delta","delta":{"text":"Reading files"}}}),
        );
        assert_eq!(tasks.snapshot()[0].output, "Reading files");
        tasks.observe(&json!({"type":"assistant","parent_tool_use_id":"tool-a",
            "message":{"content":[{"type":"text","text":"Reading files"}]}}));
        assert_eq!(tasks.snapshot()[0].output, "Reading files\n");
        tasks.observe(
            &json!({"type":"system","subtype":"task_notification","task_id":"agent-a",
            "status":"completed","summary":"No findings","run_id":"01"}),
        );
        assert!(!tasks.snapshot()[0].is_running());
        tasks.stopped("agent-a", "01");
        assert_eq!(tasks.snapshot()[0].status, "completed");
        tasks.observe(
            &json!({"type":"system","subtype":"task_started","task_id":"agent-a","run_id":"02"}),
        );
        tasks.stopped("agent-a", "01");
        tasks.observe(
            &json!({"type":"system","subtype":"task_notification","task_id":"agent-a",
            "status":"failed","run_id":"01"}),
        );
        assert!(tasks.snapshot()[0].is_running());
        tasks.exited();
        assert_eq!(tasks.snapshot()[0].status, "failed");
    }

    #[test]
    fn snapshots_keep_completed_tasks_without_regression_and_bound_unicode_output() {
        let tasks = NativeTasks::default();
        tasks.observe(
            &json!({"type":"system","subtype":"background_tasks_changed","tasks":[
            {"task_id":"agent-a","task_type":"local_agent","tool_use_id":"tool-a"}]}),
        );
        tasks.observe(&json!({"type":"assistant","parent_tool_use_id":"tool-a",
            "message":{"content":[{"text":"界".repeat(20000)}]}}));
        assert!(tasks.snapshot()[0].output.len() <= OUTPUT_BYTES);
        tasks.observe(&json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}));
        assert_eq!(tasks.snapshot()[0].status, "completed");
        tasks.observe(&json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"agent-a"}]}));
        assert_eq!(tasks.snapshot()[0].status, "completed");
    }

    #[test]
    fn newer_progress_precedes_start_and_stopped_partial_output_is_retained() {
        let tasks = NativeTasks::default();
        tasks.observe(
            &json!({"type":"system","subtype":"task_started","task_id":"agent-a",
            "tool_use_id":"old-tool","run_id":"01"}),
        );
        tasks.observe(
            &json!({"type":"system","subtype":"task_progress","task_id":"agent-a",
            "tool_use_id":"new-tool","run_id":"02"}),
        );
        tasks.observe(
            &json!({"type":"system","subtype":"task_started","task_id":"agent-a",
            "tool_use_id":"old-tool","run_id":"01"}),
        );
        tasks.observe(
            &json!({"type":"stream_event","parent_tool_use_id":"new-tool","event":{
            "type":"content_block_delta","delta":{"text":"Unfinished findings"}}}),
        );
        tasks.observe(
            &json!({"type":"system","subtype":"task_notification","task_id":"agent-a",
            "run_id":"02","status":"stopped"}),
        );
        assert_eq!(tasks.snapshot()[0].output, "Unfinished findings");
        assert_eq!(tasks.snapshot()[0].run_id, "02");
        assert_eq!(tasks.snapshot()[0].status, "stopped");
    }
}
