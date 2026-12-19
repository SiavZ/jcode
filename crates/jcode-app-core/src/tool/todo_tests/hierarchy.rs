// Purpose: Check phase and lane hierarchy flattening, malformed structure rejection, open item field validation, patch membership inheritance and atomic invalid writes.
// Invariants: Invalid hierarchy writes leave stored todos unchanged and patched items keep or inherit their phase and lane.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests/hierarchy.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn hierarchy_invalid_writes_are_atomic() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = "hierarchy-atomic";
    let tool = TodoTool::new();
    let valid = json!({"phases":[{"phase":1,"lanes":[{"lane":"x","items":[
        {"id":"a","content":"original","status":"pending","priority":"high"}
    ]}]}]});
    tool.execute(valid.clone(), test_ctx(session))
        .await
        .unwrap();
    let before = load_todos(session).unwrap();
    let mut invalid = valid;
    invalid["phases"][0]["lanes"][0]["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"a"}));
    for input in [
        invalid,
        json!({"update":[{"id":"a","content":"changed"}],"add":[{"id":"b","phase":0,"lane":"x"}]}),
        json!({"update":[{"id":"a","content":"changed"},{"id":"missing","status":"pending"}]}),
    ] {
        assert!(tool.execute(input, test_ctx(session)).await.is_err());
        assert_eq!(load_todos(session).unwrap(), before);
    }
    tool.execute(json!({"phases":[]}), test_ctx(session))
        .await
        .unwrap();
    assert!(load_todos(session).unwrap().is_empty());
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}
#[test]
fn hierarchy_flattens_and_clears() {
    let input = json!({"phases":[{"phase":2,"lanes":[{"lane":"parser","items":[
        {"id":"a","content":"A","status":"pending","priority":"high"}
    ]}]}]});
    let parsed = parse_todo_input(input.clone()).unwrap().todos.unwrap();
    assert_eq!(parsed[0].stage, Some(2));
    assert_eq!(parsed[0].group.as_deref(), Some("parser"));
    assert_eq!(todo_write_mode(&input), "full");
    assert!(
        parse_todo_input(json!({"phases":[]}))
            .unwrap()
            .todos
            .unwrap()
            .is_empty()
    );
    let flattened =
        apply_todo_patch(input, || panic!("replacement must not load stored list")).unwrap();
    assert!(flattened.get("phases").is_none());
    assert_eq!(flattened["todos"][0]["stage"], 2);
}

#[test]
fn hierarchy_rejects_malformed_structures() {
    assert!(
        parse_todo_input(json!({"phases": null}))
            .unwrap()
            .todos
            .is_none()
    );
    let item = json!({"id":"a","content":"A","status":"pending","priority":"high"});
    let lane = json!({"lane":"x","items":[item]});
    let phase = json!({"phase":1,"lanes":[lane]});
    for bad in [
        json!({}),
        json!([null]),
        json!([{"phase":0,"lanes":[lane]}]),
        json!([{"phase":1.5,"lanes":[lane]}]),
        json!([{"phase":1}]),
        json!([{"phase":1,"lanes":[]}]),
        json!([{"phase":1,"lanes":{}}]),
        json!([{"phase":1,"lanes":[{"lane":" ","items":[item]}]}]),
        json!([{"phase":1,"lanes":[{"lane":"x"}]}]),
        json!([{"phase":1,"lanes":[{"lane":"x","items":[]}]}]),
        json!([{"phase":1,"lanes":[{"lane":"x","items":[null]}]}]),
        json!([phase, phase]),
        json!([{"phase":1,"lanes":[lane,lane]}]),
        json!([{"phase":1,"lanes":[lane,{"lane":"y","items":[item]}]}]),
    ] {
        assert!(
            parse_todo_input(json!({"phases":bad})).is_err(),
            "accepted {bad}"
        );
    }
    for key in ["phase", "stage", "wave", "lane", "group"] {
        let mut item = item.clone();
        item[key] = json!(1);
        assert!(
            parse_todo_input(json!({"phases":[{"phase":1,"lanes":[{"lane":"x","items":[item]}]}]}))
                .is_err()
        );
    }
    for key in ["todos", "update", "add", "remove", "cancel"] {
        let mut input = json!({"phases":[]});
        input[key] = json!([]);
        assert!(apply_todo_patch(input, || json!([])).is_err());
    }
}

#[test]
fn hierarchy_open_items_validate_fields_and_types() {
    let wrap =
        |item: Value| json!({"phases":[{"phase":1,"lanes":[{"lane":"work","items":[item]}]}]});
    let item = json!({"name":"Implement","description":"Keep the full brief",
        "status":"pending","priority":"high","confidence":"validated",
        "waiting_on":{"ids":["background_1"],"reason":"Build running"},
        "requires_user_auth":{"reason":"Sign in"}});
    let parsed = parse_todo_input(wrap(item.clone())).unwrap().todos.unwrap();
    assert_eq!(parsed[0].content, "Implement");
    assert_eq!(parsed[0].details.as_deref(), Some("Keep the full brief"));
    assert_eq!(parsed[0].waiting_on, ["background_1"]);
    assert_eq!(parsed[0].waiting_reason.as_deref(), Some("Build running"));
    assert!(parsed[0].requires_user_auth.is_some());
    for (field, value) in [
        ("statuss", json!("completed")),
        ("after", json!("Other")),
        ("lane_dependencies", json!(["Other"])),
        ("description", json!(42)),
        ("confidence", json!("certain")),
        ("status", json!("unknown")),
        ("priority", json!([])),
        ("waiting_on", json!({"ids":42,"reason":"Build"})),
        ("requires_user_auth", json!({"reason":42})),
    ] {
        let mut invalid = item.clone();
        invalid[field] = value;
        assert!(parse_todo_input(wrap(invalid)).is_err(), "accepted {field}");
    }
    // Legacy storage fields and the bare waiting ID list remain accepted.
    let legacy = json!({"id":"legacy","content":"Legacy","details":"Brief",
        "status":"pending","priority":"high","confidence":"plausible",
        "confidence_history":[],"blocked_by":[],"assigned_to":"@self",
        "waiting_on":["background_1"],"waiting_reason":"Building"});
    assert!(parse_todo_input(wrap(legacy)).is_ok());
    let mut cleared = item;
    cleared["waiting_on"] = Value::Null;
    cleared["requires_user_auth"] = Value::Null;
    let parsed = parse_todo_input(wrap(cleared)).unwrap().todos.unwrap();
    assert!(parsed[0].waiting_on.is_empty());
    assert!(parsed[0].requires_user_auth.is_none());
}

#[test]
fn hierarchy_patch_inherits_and_preserves_membership() {
    let stored = json!([{"id":"a","content":"A","status":"pending","priority":"high","stage":2,"group":"x"}]);
    let result = apply_todo_patch(
        json!({"update":[{"id":"a","content":"changed"}],
        "add":[{"id":"b","content":"B","status":"pending","priority":"high","after":"a"}]}),
        || stored.clone(),
    )
    .unwrap();
    let todos = parse_todo_input(result).unwrap().todos.unwrap();
    assert_eq!(todos.len(), 2);
    for todo in todos {
        assert_eq!(todo.stage, Some(2));
        assert_eq!(todo.group.as_deref(), Some("x"));
    }
    for patch in [
        json!({"add":[{"id":"b"}]}),
        json!({"add":[{"id":"b","after":"missing"}]}),
        json!({"update":[{"id":"a","phase":0}]}),
        json!({"update":[{"id":"a","lane":""}]}),
        json!({"update":[{"id":"a","phase":1,"stage":2}]}),
        json!({"update":[{"id":"a","lane":"x","group":"y"}]}),
        json!({"update":[{"id":"a","items":[]}]}),
        json!({"remove":[42]}),
    ] {
        assert!(apply_todo_patch(patch, || stored.clone()).is_err());
        assert_eq!(stored[0]["content"], "A");
    }
}
