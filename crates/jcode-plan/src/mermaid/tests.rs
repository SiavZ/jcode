// Purpose: Exercise graph classes, escaping, layout direction and truncation on synthetic plans.
// Invariants: Check duplicate sanitized IDs, dropped self edges and the linked summary of omitted tasks.
// Outbound module/file tree:
// crates/jcode-plan/src/mermaid/tests.rs
// ├── crates/jcode-plan/src/mermaid.rs
// └── crates/jcode-plan/src/model.rs
use super::*;

fn item(id: &str, content: &str, status: &str, blocked_by: &[&str]) -> PlanItem {
    PlanItem {
        content: content.to_string(),
        status: status.to_string(),
        priority: "normal".to_string(),
        id: id.to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: blocked_by.iter().map(|s| s.to_string()).collect(),
        assigned_to: None,
    }
}

#[test]
fn empty_plan_yields_no_graph() {
    assert!(swarm_plan_mermaid(&[]).is_none());
}

#[test]
fn graph_has_nodes_edges_and_status_classes() {
    let mut assigned = item("b-2", "carve the gallery band", "running", &["a-1"]);
    assigned.assigned_to = Some("worker-fox".to_string());
    let items = vec![
        item("a-1", "wire the bus tap", "completed", &[]),
        assigned,
        item("c-3", "run the ui tests", "queued", &["b-2"]),
    ];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(graph.starts_with("flowchart TD"), "got: {graph}");
    assert!(
        graph.contains("t_a_1[\"✓ wire the bus tap\"]:::done"),
        "got: {graph}"
    );
    assert!(graph.contains(":::active"), "got: {graph}");
    assert!(graph.contains("@worker-fox"), "got: {graph}");
    assert!(
        !graph.contains("<br"),
        "labels must stay single-line: {graph}"
    );
    assert!(graph.contains("t_a_1 --> t_b_2"), "got: {graph}");
    assert!(graph.contains("t_b_2 --> t_c_3"), "got: {graph}");
    assert!(graph.contains("classDef done"), "got: {graph}");
}

#[test]
fn labels_are_sanitized_and_truncated() {
    let items = vec![item(
        "x!y",
        "a \"quoted\" [bracketed]\nmultiline label that is much longer than the cap allows here",
        "weird-status",
        &["missing-dep"],
    )];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    // Quotes/brackets/newlines neutralized; unresolvable dep -> blocked.
    assert!(
        graph.contains("t_x_y[\"⏸ a ’quoted’ (bracketed( multiline"),
        "got: {graph}"
    );
    assert!(graph.contains(":::blocked"), "got: {graph}");
    assert!(graph.contains('…'), "expected truncation: {graph}");
    // Edge to an undrawn/missing dependency is dropped.
    assert!(!graph.contains("-->"), "got: {graph}");
}

#[test]
fn quotes_never_survive_into_labels() {
    // A lone apostrophe inside a quoted mermaid label shatters the graph
    // into phantom nodes (renderer tokenizer bug), so both quote chars
    // must be replaced, not passed through.
    let items = vec![item(
        "q",
        "verify the work of 'fix-swarm-member-task'",
        "queued",
        &[],
    )];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(!graph.contains('\''), "raw apostrophe leaked: {graph}");
    assert!(
        graph.contains("’fix-swarm-member-task’"),
        "expected typographic replacement: {graph}"
    );
}

#[test]
fn session_id_assignees_shorten_to_friendly_name() {
    let mut assigned = item("t1", "do the thing", "running", &[]);
    assigned.assigned_to = Some("session_hamster_1783199147688_8fa34a84b95fe291".to_string());
    let graph = swarm_plan_mermaid(&[assigned]).expect("graph");
    assert!(graph.contains("· @hamster\""), "got: {graph}");
    assert!(
        !graph.contains("8fa34a84b95fe291"),
        "raw session id leaked into label: {graph}"
    );
}

#[test]
fn gate_nodes_render_as_hexagons() {
    let items = vec![
        item("work", "implement the feature", "completed", &[]),
        item("work::gate", "verify the work", "queued", &["work"]),
    ];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(
        graph.contains("t_work__gate{{\"· verify the work\"}}:::pending"),
        "gate should be a hexagon: {graph}"
    );
    assert!(
        graph.contains("t_work[\"✓ implement the feature\"]:::done"),
        "normal tasks stay rectangles: {graph}"
    );
}

#[test]
fn queued_items_with_unmet_deps_render_blocked() {
    let items = vec![
        item("dep", "still running", "running", &[]),
        item("waiting", "waits on dep", "queued", &["dep"]),
    ];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(
        graph.contains("t_waiting[\"⏸ waits on dep\"]:::blocked"),
        "dep-blocked queued item should style as blocked: {graph}"
    );
}

#[test]
fn small_graphs_stay_td_large_or_wide_fan_in_switch_to_lr() {
    let small: Vec<PlanItem> = (0..5)
        .map(|i| item(&format!("s{i}"), &format!("task {i}"), "queued", &[]))
        .collect();
    assert!(
        swarm_plan_mermaid(&small)
            .expect("graph")
            .starts_with("flowchart TD"),
        "small plans keep TD"
    );

    // Large connected plan (shallow fan-out from one root) switches to LR.
    let mut large = vec![item("root", "kick off", "completed", &[])];
    large
        .extend((0..14).map(|i| item(&format!("l{i}"), &format!("task {i}"), "queued", &["root"])));
    assert!(
        swarm_plan_mermaid(&large)
            .expect("graph")
            .starts_with("flowchart LR"),
        "large plans switch to LR"
    );

    // Large but structureless (no edges at all): LR would pack one long
    // row, so flat lists stay TD.
    let flat: Vec<PlanItem> = (0..15)
        .map(|i| item(&format!("f{i}"), &format!("task {i}"), "queued", &[]))
        .collect();
    assert!(
        swarm_plan_mermaid(&flat)
            .expect("graph")
            .starts_with("flowchart TD"),
        "flat lists stay TD"
    );

    // Large but chain-shaped (depth > LR_MAX_DEPTH): LR would render one
    // endless horizontal row, so deep chains stay TD.
    let chain: Vec<PlanItem> = (0..15usize)
        .map(|i| {
            let dep = format!("c{}", i.saturating_sub(1));
            let deps: Vec<&str> = if i == 0 { vec![] } else { vec![dep.as_str()] };
            item(&format!("c{i}"), &format!("step {i}"), "queued", &deps)
        })
        .collect();
    assert!(
        swarm_plan_mermaid(&chain)
            .expect("graph")
            .starts_with("flowchart TD"),
        "deep chains stay TD"
    );

    // 6 nodes but one gate collecting 5 deps: fan-in forces LR.
    let mut wide: Vec<PlanItem> = (0..5)
        .map(|i| item(&format!("w{i}"), &format!("task {i}"), "completed", &[]))
        .collect();
    let deps: Vec<String> = (0..5).map(|i| format!("w{i}")).collect();
    let dep_refs: Vec<&str> = deps.iter().map(String::as_str).collect();
    wide.push(item("gate", "verify all", "queued", &dep_refs));
    assert!(
        swarm_plan_mermaid(&wide)
            .expect("graph")
            .starts_with("flowchart LR"),
        "wide fan-in switches to LR"
    );
}

#[test]
fn duplicate_sanitized_ids_get_suffixed_and_self_edges_drop() {
    let items = vec![
        item("a-1", "first flavor", "completed", &["a-1"]),
        item("a_1", "second flavor", "running", &["a-1"]),
    ];
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(graph.contains("t_a_1[\"✓ first flavor\"]"), "got: {graph}");
    assert!(
        graph.contains("t_a_1_2[\"▶ second flavor\"]"),
        "colliding sanitized id must be suffixed, not silently merged: {graph}"
    );
    assert!(
        !graph.contains("t_a_1 --> t_a_1\n"),
        "self-dependency edges must be dropped: {graph}"
    );
    assert!(graph.contains("t_a_1 --> t_a_1_2"), "got: {graph}");
}

#[test]
fn oversized_plans_truncate_dropping_done_first_with_linked_summary_node() {
    // 25 completed + 15 queued: the queued (live) tasks must all survive
    // truncation, completed ones fill the remaining slots.
    let mut items: Vec<PlanItem> = (0..25)
        .map(|i| {
            item(
                &format!("d{i}"),
                &format!("done task {i}"),
                "completed",
                &[],
            )
        })
        .collect();
    items.extend((0..15).map(|i| item(&format!("q{i}"), &format!("live task {i}"), "queued", &[])));
    let graph = swarm_plan_mermaid(&items).expect("graph");
    assert!(graph.contains("…and 10 more tasks"), "got: {graph}");
    for i in 0..15 {
        assert!(
            graph.contains(&format!("live task {i}")),
            "live task {i} must survive truncation: {graph}"
        );
    }
    assert!(
        !graph.contains("done task 20"),
        "oldest surplus done tasks are dropped: {graph}"
    );
    // The summary node is tied into the graph rather than floating.
    assert!(graph.contains("-.-> more"), "got: {graph}");
}
