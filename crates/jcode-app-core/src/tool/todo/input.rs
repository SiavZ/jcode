// Purpose: Parse todo tool input, flattening phase and lane hierarchies, normalizing pause fields and validating membership, ids, statuses and goal delivery states.
// Invariants: Removed blocker fields are rejected with migration guidance, hierarchical items cannot own membership, duplicate phases, lanes and ids fail, and every goal needs a delivery state.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo_names.rs
// ├── crates/jcode-app-core/src/tool/todo_normalize.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

/// Resolve the item pause fields at the tool boundary. `waiting_on` arrives as
/// `{ids, reason}` (a bare ID list is still accepted) and is stored as the ID
/// list plus `waiting_reason`. Items have no block of their own, so the removed
/// blocker fields are rejected with the replacement spelled out.
pub(super) fn normalize_item_pauses(input: &mut Value) -> Result<()> {
    let Some(obj) = input.as_object_mut() else {
        return Ok(());
    };
    for key in ["update", "add", "todos"] {
        let Some(items) = obj.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        for item in items {
            let Some(fields) = item.as_object_mut() else {
                continue;
            };
            for removed in ["external_blocker", "completely_blocked"] {
                if fields.get(removed).is_some_and(|value| !value.is_null()) {
                    bail!(
                        "{removed} was removed: todos cannot be blocked. Use waiting_on for \
                         running tasks or other agents, requires_user_auth when the step needs a login \
                         or credential only the user has, or the goal's cannot_complete when the goal \
                         is impossible. Otherwise keep working."
                    );
                }
                fields.remove(removed);
            }
            let Some(waiting) = fields.get_mut("waiting_on") else {
                continue;
            };
            if let Value::String(raw) = waiting
                && let Ok(parsed @ (Value::Object(_) | Value::Array(_) | Value::Null)) =
                    serde_json::from_str::<Value>(raw.trim())
            {
                *waiting = parsed;
            }
            // Writing `{ids, reason}` replaces the reason. A bare list is
            // either a model write without a reason (clears it) or an already
            // normalized item, whose resolved reason must survive a second pass.
            match waiting {
                Value::Object(wait) => {
                    let reason = wait
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|reason| !reason.is_empty())
                        .map(|reason| json!(reason));
                    *waiting = wait.remove("ids").unwrap_or(Value::Null);
                    fields.insert("waiting_reason".into(), reason.unwrap_or(Value::Null));
                }
                _ => {
                    fields.entry("waiting_reason").or_insert(Value::Null);
                }
            }
        }
    }
    Ok(())
}

/// Every key an update may carry once names and pauses are normalized: the
/// stored todo fields plus their public aliases.
pub(super) const UPDATE_FIELDS: &[&str] = &[
    "id",
    "content",
    "details",
    "status",
    "priority",
    "group",
    "lane",
    "stage",
    "phase",
    "wave",
    "lane_after",
    "lane_dependencies",
    "lane_owner",
    "confidence",
    "completion_confidence",
    "confidence_history",
    "blocked_by",
    "waiting_on",
    "waiting_reason",
    "requires_user_auth",
    "assigned_to",
    "intent",
];

#[derive(Deserialize)]
pub(super) struct TodoInput {
    pub(super) future_work: Option<Vec<crate::todo::FutureDirection>>,
    pub(super) todos: Option<Vec<TodoItem>>,
    pub(super) goals: Option<Vec<TodoGoal>>,
    pub(super) plan: Option<TodoPlan>,
}

pub(super) fn parse_todo_input(input: Value) -> Result<TodoInput> {
    let mut input = input;
    names::normalize_public_input(&mut input, &[])?;
    flatten_phases(&mut input)?;
    normalize_item_pauses(&mut input)?;
    let input = normalize_todo_input(input);
    // Validate submissions here, not on TodoGoal, which also reads legacy storage.
    if let Some(goals) = input.get("goals").and_then(Value::as_array) {
        for (index, goal) in goals.iter().enumerate() {
            if goal.get("delivery_state").is_none_or(Value::is_null) {
                bail!("goals[{index}].delivery_state is required and must not be null");
            }
        }
    }
    let params: TodoInput = serde_json::from_value(input)?;
    if let Some(todos) = &params.todos {
        let mut ids = std::collections::HashSet::new();
        for todo in todos {
            if !ids.insert(&todo.id) {
                bail!("duplicate todo id {:?}", todo.id);
            }
        }
    }
    if let Some(todo) = params.todos.as_ref().and_then(|todos| {
        todos
            .iter()
            .find(|todo| crate::todo::canonical_todo_status(&todo.status).is_none())
    }) {
        bail!(
            "invalid todo status {:?}; expected one of: pending, in_progress, completed; use cancel to withdraw work",
            todo.status
        );
    }
    Ok(params)
}

/// Validate aliases before serde can silently select or duplicate membership.
pub(super) fn validate_membership(fields: &serde_json::Map<String, Value>) -> Result<()> {
    if ["phases", "lanes", "items"]
        .iter()
        .any(|key| fields.contains_key(*key))
    {
        bail!("incremental items must not contain hierarchy containers");
    }
    for keys in [
        ["phase", "stage", "wave"].as_slice(),
        ["lane", "group"].as_slice(),
    ] {
        let values: Vec<_> = keys.iter().filter_map(|key| fields.get(*key)).collect();
        if values.windows(2).any(|pair| pair[0] != pair[1]) {
            bail!("conflicting membership fields: {keys:?}");
        }
        for value in values {
            if keys[0] == "phase" {
                if !value
                    .as_u64()
                    .is_some_and(|phase| phase > 0 && phase <= u32::MAX as u64)
                {
                    bail!("phase must be a positive integer");
                }
            } else if !value.as_str().is_some_and(|lane| !lane.trim().is_empty()) {
                bail!("lane must be a nonempty string");
            }
        }
    }
    Ok(())
}

/// Only the public boundary is hierarchical. Storage and swarm retain stage/group.
pub(super) fn flatten_phases(input: &mut Value) -> Result<()> {
    let Some(obj) = input.as_object_mut() else {
        return Ok(());
    };
    let Some(phases) = obj.get("phases").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    if ["todos", "update", "add", "remove", "cancel"]
        .iter()
        .any(|key| obj.get(*key).is_some_and(|v| !v.is_null()))
    {
        bail!("send phases or legacy todos or incremental edits, not both");
    }
    let phases = phases
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("phases must be an array"))?;
    let mut phase_ids = std::collections::HashSet::new();
    let mut item_ids = std::collections::HashSet::new();
    let mut todos = Vec::new();
    for phase in phases {
        let phase = phase
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("phase must be an object"))?;
        if phase
            .keys()
            .any(|key| !["phase", "lanes"].contains(&key.as_str()))
        {
            bail!("unexpected phase field");
        }
        let number = phase
            .get("phase")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0 && *n <= u32::MAX as u64)
            .ok_or_else(|| anyhow::anyhow!("phase must be a positive integer"))?;
        if !phase_ids.insert(number) {
            bail!("duplicate phase {number}");
        }
        let lanes = phase
            .get("lanes")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("phase needs nonempty lanes"))?;
        let mut lane_ids = std::collections::HashSet::new();
        for lane in lanes {
            let lane = lane
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("lane must be an object"))?;
            if lane
                .keys()
                .any(|key| !["lane", "items", "after", "owner"].contains(&key.as_str()))
            {
                bail!("unexpected lane field");
            }
            let name = lane
                .get("lane")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("lane must be a nonempty string"))?;
            if !lane_ids.insert(name) {
                bail!("duplicate lane {name:?}");
            }
            let items = lane
                .get("items")
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("lane needs nonempty items"))?;
            for item in items {
                let mut item = item
                    .as_object()
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("item must be an object"))?;
                if [
                    "phase",
                    "lane",
                    "stage",
                    "group",
                    "wave",
                    "lane_after",
                    "lane_dependencies",
                    "lane_owner",
                ]
                .iter()
                .any(|key| item.contains_key(*key))
                {
                    bail!("hierarchical items must not own phase/lane/stage/group membership");
                }
                for key in item.keys() {
                    // Pause normalization below still handles legacy null
                    // blocker keys and supplies their migration guidance.
                    if !UPDATE_FIELDS.contains(&key.as_str())
                        && !["external_blocker", "completely_blocked"].contains(&key.as_str())
                    {
                        bail!("unexpected phase item field {key:?}");
                    }
                }
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("item needs id"))?;
                if id.trim().is_empty() {
                    bail!("item needs a nonempty id");
                }
                if !item_ids.insert(id.to_string()) {
                    bail!("duplicate todo id {id:?}");
                }
                item.insert("stage".into(), json!(number));
                item.insert("group".into(), json!(name));
                if let Some(after) = lane.get("after") {
                    item.insert("lane_after".into(), after.clone());
                }
                if let Some(owner) = lane.get("owner").filter(|owner| !owner.is_null()) {
                    item.insert("lane_owner".into(), owner.clone());
                }
                todos.push(Value::Object(item));
            }
        }
    }
    obj.remove("phases");
    obj.insert("todos".into(), Value::Array(todos));
    Ok(())
}
