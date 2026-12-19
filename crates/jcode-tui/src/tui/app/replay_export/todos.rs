// Purpose: Normalize saved and public todo formats and restore recorded task state for replay.
// Invariants: Resolve named dependencies to stable IDs and validate todo, plan and goal shapes before replacement.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay_export/todos.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/replay_export/todos.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// └── crates/jcode-tui/src/tui/app/replay_live.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn restore_replay_todos_json(&mut self, output: &str) {
        if let Some(payload) = todo_snapshot_from_output(output) {
            self.pinned_todos_payload = Some(payload);
        }
    }
}
pub(in crate::tui::app) fn normalize_todo_snapshot(value: Value) -> Result<String> {
    let mut payload = if value.is_array() {
        json!({"todos": value})
    } else {
        value
    };
    let todos = payload
        .get_mut("todos")
        .and_then(Value::as_array_mut)
        .context("todo snapshot requires a todos array")?;
    let named_ids: std::collections::HashMap<String, Value> = todos
        .iter()
        .enumerate()
        .filter_map(|(index, todo)| {
            let name = todo.get("name").or_else(|| todo.get("content"))?.as_str()?;
            Some((
                name.to_owned(),
                todo.get("id")
                    .cloned()
                    .unwrap_or_else(|| json!(format!("replay_{index}"))),
            ))
        })
        .collect();
    for (index, todo) in todos.iter_mut().enumerate() {
        let fields = todo
            .as_object_mut()
            .context("todo item must be an object")?;
        // New tool output uses public task names. Preserve all other recorded
        // fields and use stable local IDs only where the public output omits one.
        if let Some(name) = fields.remove("name") {
            fields.insert("content".into(), name);
        }
        if let Some(description) = fields.remove("description") {
            fields.insert("details".into(), description);
        }
        if let Some(phase) = fields.remove("phase") {
            fields.insert("stage".into(), phase);
        }
        if let Some(mut dependencies) = fields.remove("lane_dependencies") {
            if let Some(dependencies) = dependencies.as_array_mut() {
                for dependency in dependencies {
                    if let Some(id) = dependency.as_str().and_then(|name| named_ids.get(name)) {
                        *dependency = id.clone();
                    }
                }
            }
            fields.insert("lane_after".into(), dependencies);
        }
        fields
            .entry("id")
            .or_insert_with(|| json!(format!("replay_{index}")));
        serde_json::from_value::<crate::todo::TodoItem>(todo.clone())
            .context("invalid todo item")?;
    }
    let object = payload
        .as_object_mut()
        .context("todo snapshot must be an object")?;
    object
        .entry("plan")
        .or_insert_with(|| json!(crate::todo::TodoPlan::default()));
    object.entry("goals").or_insert_with(|| json!([]));
    let _: crate::todo::TodoPlan =
        serde_json::from_value(payload["plan"].clone()).context("invalid todo plan")?;
    let _: Vec<crate::todo::TodoGoal> =
        serde_json::from_value(payload["goals"].clone()).context("invalid todo goals")?;
    Ok(serde_json::to_string(&payload)?)
}

/// Todo tools historically returned a JSON array followed by labeled JSON
/// sections. Decode those sections without interpreting model-generated prose.
pub(in crate::tui::app) fn todo_snapshot_from_output(output: &str) -> Option<String> {
    let output = crate::tui::ui::strip_todo_tool_output_headers(output);
    let mut stream = serde_json::Deserializer::from_str(output.trim_start()).into_iter::<Value>();
    let first = match stream.next()? {
        Ok(value) => value,
        Err(error) => {
            crate::logging::debug(&format!("Cannot decode replay todo snapshot: {error}"));
            return None;
        }
    };
    let mut payload = if first.is_array() {
        json!({"todos": first})
    } else {
        first
    };
    for (label, field) in [("\n\nPlan:\n", "plan"), ("\n\nGoals:\n", "goals")] {
        if let Some((_, rest)) = output.split_once(label) {
            let value = match serde_json::Deserializer::from_str(rest)
                .into_iter::<Value>()
                .next()?
            {
                Ok(value) => value,
                Err(error) => {
                    crate::logging::debug(&format!("Cannot decode replay todo {field}: {error}"));
                    return None;
                }
            };
            payload.as_object_mut()?.insert(field.into(), value);
        }
    }
    match normalize_todo_snapshot(payload) {
        Ok(snapshot) => Some(snapshot),
        Err(error) => {
            crate::logging::debug(&format!("Invalid replay todo snapshot: {error}"));
            None
        }
    }
}
