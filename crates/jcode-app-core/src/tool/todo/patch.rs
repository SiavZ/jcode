// Purpose: Turn update, add, remove and cancel edits into a full todo list so every downstream todo rule runs on one path.
// Invariants: Full replacements and incremental edits are exclusive, unknown update fields and conflicting edits fail, lane-wide fields apply to the whole lane, and a cancelled todo cannot remain another todo's prerequisite.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo_names.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
use super::*;

/// A lane-wide field edit naming one member applies atomically to its entire
/// lane (`lane_after`, `lane_owner`).
fn patch_lane_field(todos: &mut [Value], id: &str, field: &str, value: Value) -> Result<()> {
    let typed: Vec<TodoItem> = serde_json::from_value(Value::Array(todos.to_vec()))?;
    let target = typed
        .iter()
        .find(|todo| todo.id == id)
        .ok_or_else(|| anyhow::anyhow!("unknown todo {id:?}"))?;
    let lane = crate::todo::stages::lane_id(target);
    for (raw, todo) in todos.iter_mut().zip(&typed) {
        if crate::todo::stages::lane_id(todo) == lane {
            raw[field] = value.clone();
        }
    }
    Ok(())
}

fn patch_lane_after(todos: &mut [Value], id: &str, value: Value) -> Result<()> {
    patch_lane_field(todos, id, "lane_after", value)
}

/// Turn incremental edits into a full `todos` list so every downstream rule
/// (status validation, confidence history, gates, lane and plan sync) runs on
/// one path. `update` changes only the given fields of todos matched by `id`;
/// `add` appends new todos (or inserts each after its `after` id); `remove`
/// drops ids. Full replacements and incremental edits are mutually exclusive.
#[cfg(test)]
pub(super) fn apply_todo_patch(input: Value, stored: impl FnOnce() -> Value) -> Result<Value> {
    prepare_todo_patch(input, stored, &mut Vec::new())
}

pub(super) fn prepare_todo_patch(
    mut input: Value,
    stored: impl FnOnce() -> Value,
    cancellations: &mut Vec<crate::todo::store::TodoCancellation>,
) -> Result<Value> {
    names::normalize_containers(&mut input);
    let patching = ["update", "add", "remove", "cancel"]
        .iter()
        .any(|key| input.get(*key).is_some_and(|value| !value.is_null()));
    let named_replacement = ["phases", "todos"]
        .iter()
        .any(|key| input.get(*key).is_some_and(names::uses_names));
    let stored = if patching || named_replacement {
        stored()
    } else {
        json!([])
    };
    names::normalize_public_input(
        &mut input,
        stored.as_array().map(Vec::as_slice).unwrap_or(&[]),
    )?;
    flatten_phases(&mut input)?;
    normalize_item_pauses(&mut input)?;
    let Some(obj) = input.as_object_mut() else {
        return Ok(input);
    };
    let patching = ["update", "add", "remove", "cancel"]
        .iter()
        .any(|key| obj.get(*key).is_some_and(|value| !value.is_null()));
    if !patching {
        return Ok(input);
    }
    if obj.get("todos").is_some_and(|value| !value.is_null()) {
        bail!("send either a full `todos` list or `update`/`add`/`cancel` edits, not both");
    }
    let parse_list = |value: Option<Value>| -> Result<Vec<Value>> {
        match value {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => Ok(items),
            Some(Value::String(raw)) if raw.trim().is_empty() => Ok(Vec::new()),
            Some(Value::String(raw)) => match serde_json::from_str::<Value>(raw.trim()) {
                Ok(Value::Array(items)) => Ok(items),
                Ok(single @ Value::Object(_)) => Ok(vec![single]),
                _ => bail!("expected a list"),
            },
            Some(single @ Value::Object(_)) => Ok(vec![single]),
            Some(other) => bail!("expected a list, got {other}"),
        }
    };
    let cancels = parse_list(obj.remove("cancel"))?;
    let updates = parse_list(obj.remove("update"))?;
    let adds = parse_list(obj.remove("add"))?;
    let removes: Vec<String> = parse_list(obj.remove("remove"))?
        .into_iter()
        .map(|value| match value {
            Value::String(id) => Ok(id),
            _ => bail!("each remove entry must be an id string"),
        })
        .collect::<Result<_>>()?;

    let Value::Array(mut todos) = stored else {
        bail!("stored todos are not a list");
    };
    let id_of = |todo: &Value| todo.get("id").and_then(Value::as_str).map(str::to_string);

    let mut cancelled_ids = std::collections::HashSet::new();
    for cancel in cancels {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Cancel {
            name: String,
            reason: String,
        }
        let Cancel { name, reason } = serde_json::from_value(cancel)?;
        let reason = reason.trim();
        if reason.is_empty() {
            bail!("cancel requires a nonempty reason");
        }
        let id = names::resolve_name(&todos, &name)?;
        if !cancelled_ids.insert(id.clone())
            || removes.contains(&id)
            || updates.iter().any(|u| u["id"].as_str() == Some(&id))
        {
            bail!("conflicting edits for cancelled todo {name:?}");
        }
        let original = todos
            .iter()
            .find(|t| t["id"].as_str() == Some(&id))
            .ok_or_else(|| anyhow::anyhow!("resolved todo {name:?} no longer exists"))?;
        cancellations.push(crate::todo::store::TodoCancellation::new(
            serde_json::from_value(original.clone())?,
            reason.to_owned(),
        ));
    }
    for update in updates {
        let Some(fields) = update.as_object() else {
            bail!("each update must be an object with an id");
        };
        let Some(id) = fields.get("id").and_then(Value::as_str) else {
            bail!("each update needs an `id`");
        };
        let Some(todo) = todos
            .iter_mut()
            .find(|todo| id_of(todo).as_deref() == Some(id))
        else {
            bail!("no todo with id {id:?}; use `add` for new todos");
        };
        let target = todo
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("stored todo {id:?} is not an object"))?;
        validate_membership(fields)?;
        // The update schema is open (see `parameters_schema`), so a misspelled
        // field would otherwise be stored and silently ignored.
        if let Some(unknown) = fields
            .keys()
            .find(|key| !UPDATE_FIELDS.contains(&key.as_str()))
        {
            bail!(
                "unknown update field {unknown:?} on {id:?}; update takes the same fields as add, plus rename_to"
            );
        }
        for (key, value) in fields {
            if key != "id" {
                // `phase`/`lane` are the card's words for `stage`/`group`;
                // write the canonical key so an alias never sits beside it.
                let key = match key.as_str() {
                    "phase" | "wave" => "stage",
                    "lane" => "group",
                    other => other,
                };
                target.insert(key.to_string(), value.clone());
            }
        }
        if let Some(value) = fields.get("lane_after") {
            patch_lane_after(&mut todos, id, value.clone())?;
        }
        if let Some(value) = fields.get("lane_owner") {
            patch_lane_field(&mut todos, id, "lane_owner", value.clone())?;
        }
    }

    for mut add in adds {
        let Some(fields) = add.as_object_mut() else {
            bail!("each added todo must be an object");
        };
        let after = fields
            .remove("after")
            .map(|value| {
                value
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("after must be a nonempty todo id"))
            })
            .transpose()?;
        validate_membership(fields)?;
        let anchor = after
            .as_ref()
            .map(|id| {
                todos
                    .iter()
                    .find(|todo| id_of(todo).as_ref() == Some(id))
                    .ok_or_else(|| anyhow::anyhow!("unknown after todo {id:?}"))
            })
            .transpose()?;
        for (public, canonical) in [("phase", "stage"), ("lane", "group")] {
            if !fields.contains_key(public) && !fields.contains_key(canonical) {
                let value = anchor
                    .and_then(|todo| todo.get(canonical).or_else(|| todo.get(public)))
                    .filter(|value| !value.is_null())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "added todo needs {public}, or an after todo with membership"
                        )
                    })?;
                fields.insert(canonical.to_string(), value.clone());
            }
        }
        for (alias, canonical) in [("phase", "stage"), ("wave", "stage"), ("lane", "group")] {
            if let Some(value) = fields.remove(alias) {
                fields.insert(canonical.into(), value);
            }
        }
        if !fields.contains_key("lane_after")
            && let Some(value) = todos
                .iter()
                .find(|todo| {
                    todo.get("stage") == fields.get("stage")
                        && todo.get("group") == fields.get("group")
                })
                .and_then(|todo| todo.get("lane_after"))
        {
            fields.insert("lane_after".into(), value.clone());
        }
        let lane_after = fields.get("lane_after").cloned();
        let id = fields.get("id").and_then(Value::as_str).map(str::to_string);
        if let Some(id) = &id
            && todos.iter().any(|todo| id_of(todo).as_deref() == Some(id))
        {
            bail!("todo id {id:?} already exists; use `update` to change it");
        }
        match after.and_then(|after| {
            todos
                .iter()
                .position(|t| id_of(t).as_deref() == Some(&after))
        }) {
            Some(index) => todos.insert(index + 1, add),
            None => todos.push(add),
        }
        if let (Some(id), Some(value)) = (id, lane_after) {
            patch_lane_after(&mut todos, &id, value)?;
        }
    }

    if !removes.is_empty() {
        todos.retain(|todo| !id_of(todo).is_some_and(|id| removes.contains(&id)));
    }

    if !cancelled_ids.is_empty() {
        todos.retain(|todo| !id_of(todo).is_some_and(|id| cancelled_ids.contains(&id)));
        for todo in &todos {
            for (field, public_field) in [
                ("lane_after", "lane_dependencies"),
                ("blocked_by", "blocked_by"),
            ] {
                if todo[field].as_array().is_some_and(|deps| {
                    deps.iter()
                        .filter_map(Value::as_str)
                        .any(|id| cancelled_ids.contains(id))
                }) {
                    bail!(
                        "cannot cancel a prerequisite of {}; redirect or clear its {public_field} in the same edit",
                        todo["content"]
                    );
                }
            }
        }
    }
    obj.insert("todos".to_string(), Value::Array(todos));
    Ok(input)
}
