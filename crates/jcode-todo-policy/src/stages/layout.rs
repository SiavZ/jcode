// Purpose: Group ordered todos into stages and lanes, normalize owners and validate lane prerequisites.
// Invariants: Use first appearance for stage order and require consistent dependencies on unique IDs in strictly earlier phases.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-task-types/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo_lane_dependency_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_name_tests.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/stages/lane_sync_tests.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/tests.rs
// └── crates/jcode-todo-policy/src/throughput.rs
use jcode_task_types::TodoItem;

/// One parallel lane inside a stage: indices into the original todo slice,
/// in list order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoLane {
    pub group: Option<String>,
    pub items: Vec<usize>,
}

/// One stage: lanes that run in parallel, in first-appearance order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoStage {
    /// The model-written stage number, `None` for an unstaged todo.
    pub number: Option<u32>,
    pub lanes: Vec<TodoLane>,
}

impl TodoStage {
    pub fn item_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.lanes
            .iter()
            .flat_map(|lane| lane.items.iter().copied())
    }

    pub fn len(&self) -> usize {
        self.lanes.iter().map(|lane| lane.items.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Trimmed, non-empty group label.
pub fn lane_group(todo: &TodoItem) -> Option<String> {
    todo.group
        .as_deref()
        .map(str::trim)
        .filter(|group| !group.is_empty())
        .map(str::to_string)
}

/// True when any todo declares a stage, which switches renderers to the
/// stage grid.
pub fn has_stages<'a>(todos: impl IntoIterator<Item = &'a TodoItem>) -> bool {
    todos.into_iter().any(|todo| todo.stage.is_some())
}

/// Prefix of swarm plan item ids that stand for a whole lane of todos.
pub const LANE_ID_PREFIX: &str = "lane:";

/// Stable id of the lane a todo belongs to: `lane:<stage>:<group>` for a
/// grouped todo, or `lane:todo:<id>` for an ungrouped one (a lane of one).
pub fn lane_id(todo: &TodoItem) -> String {
    match lane_group(todo) {
        Some(group) => format!(
            "{LANE_ID_PREFIX}{}:{group}",
            todo.stage.map_or_else(String::new, |n| n.to_string())
        ),
        None => format!("{LANE_ID_PREFIX}todo:{}", todo.id),
    }
}

/// Lay out `todos` into stages and lanes. Every index appears exactly once.
pub fn stage_layout(todos: &[&TodoItem]) -> Vec<TodoStage> {
    let mut stages: Vec<TodoStage> = Vec::new();
    for (index, todo) in todos.iter().enumerate() {
        let stage_index = match todo.stage {
            Some(number) => match stages.iter().position(|s| s.number == Some(number)) {
                Some(found) => found,
                None => {
                    stages.push(TodoStage {
                        number: Some(number),
                        lanes: Vec::new(),
                    });
                    stages.len() - 1
                }
            },
            None => {
                stages.push(TodoStage {
                    number: None,
                    lanes: Vec::new(),
                });
                stages.len() - 1
            }
        };
        let stage = &mut stages[stage_index];
        let group = lane_group(todo);
        let existing = group.as_ref().and_then(|group| {
            stage
                .lanes
                .iter()
                .position(|l| l.group.as_ref() == Some(group))
        });
        match existing {
            Some(lane) => stage.lanes[lane].items.push(index),
            None => stage.lanes.push(TodoLane {
                group,
                items: vec![index],
            }),
        }
    }
    stages
}

/// Validate lane-wide prerequisites against phase order of first appearance,
/// not numeric phase labels. Restricting edges to earlier phases prevents cycles.
pub fn validate_lane_dependencies(todos: &[TodoItem]) -> Result<(), String> {
    let refs: Vec<_> = todos.iter().collect();
    let stages = stage_layout(&refs);
    let mut positions = std::collections::HashMap::new();
    for (phase, stage) in stages.iter().enumerate() {
        for index in stage.item_indices() {
            if positions.insert(todos[index].id.as_str(), phase).is_some() {
                return Err(format!("duplicate todo id {:?}", todos[index].id));
            }
        }
    }
    for (phase, stage) in stages.iter().enumerate() {
        for lane in &stage.lanes {
            if let Some(owner) = todos[lane.items[0]].lane_owner.as_deref()
                && !matches!(owner, "worker" | "self")
            {
                return Err(format!(
                    "lane owner must be \"worker\" or \"self\", got {owner:?}"
                ));
            }
            let expected = &todos[lane.items[0]].lane_after;
            if lane.items.iter().any(|&i| &todos[i].lane_after != expected) {
                return Err("lane_after must be consistent across every lane member".into());
            }
            let Some(dependencies) = expected else {
                continue;
            };
            if dependencies.is_empty() {
                return Err(
                    "lane_after must be nonempty, or null for the default phase barrier".into(),
                );
            }
            let mut seen = std::collections::HashSet::new();
            for id in dependencies {
                if id.trim().is_empty() || !seen.insert(id) {
                    return Err("lane_after must contain unique nonempty todo IDs".into());
                }
                match positions.get(id.as_str()) {
                    Some(&position) if position < phase => {}
                    Some(_) => {
                        return Err(format!(
                            "lane_after todo {id:?} must be in a strictly earlier phase"
                        ));
                    }
                    None => return Err(format!("unknown lane_after todo {id:?}")),
                }
            }
        }
    }
    Ok(())
}

/// Whether this todo's lane asked for a dedicated auto-spawned swarm worker.
pub fn lane_requests_worker(todo: &TodoItem) -> bool {
    todo.lane_owner.as_deref() == Some(crate::LANE_OWNER_WORKER)
}

/// Make `lane_owner` lane-wide: every member takes the value of the lane's
/// first member that sets one, so adding an item to a worker lane keeps it a
/// worker lane and a single-item edit flips the whole lane.
pub fn normalize_lane_owners(todos: &mut [TodoItem]) {
    let mut owners: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for todo in todos.iter() {
        let entry = owners.entry(lane_id(todo)).or_insert(None);
        if entry.is_none() {
            *entry = todo.lane_owner.clone();
        }
    }
    for todo in todos.iter_mut() {
        let owner = owners.get(&lane_id(todo)).cloned().flatten();
        // `self` is the default; store only the meaningful value.
        todo.lane_owner = owner.filter(|owner| owner != "self");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(id: &str, stage: Option<u32>, group: Option<&str>) -> TodoItem {
        TodoItem {
            id: id.to_string(),
            content: id.to_string(),
            status: "pending".to_string(),
            priority: "high".to_string(),
            stage,
            group: group.map(str::to_string),
            ..Default::default()
        }
    }

    fn shape(todos: &[TodoItem]) -> Vec<Vec<Vec<usize>>> {
        let refs: Vec<&TodoItem> = todos.iter().collect();
        stage_layout(&refs)
            .into_iter()
            .map(|stage| stage.lanes.into_iter().map(|lane| lane.items).collect())
            .collect()
    }

    #[test]
    fn unstaged_list_is_sequential() {
        let todos = [todo("a", None, None), todo("b", None, Some("g"))];
        assert_eq!(shape(&todos), vec![vec![vec![0]], vec![vec![1]]]);
    }

    #[test]
    fn groups_become_lanes_and_stage_numbers_collect_across_the_list() {
        let todos = [
            todo("p1", Some(1), Some("parser")),
            todo("u1", Some(1), Some("ui")),
            todo("p2", Some(1), Some("parser")),
            todo("loose", Some(1), None),
            todo("i1", Some(2), Some("integration")),
            todo("d1", Some(1), Some("docs")),
        ];
        assert_eq!(
            shape(&todos),
            vec![vec![vec![0, 2], vec![1], vec![3], vec![5]], vec![vec![4]],]
        );
    }
}
