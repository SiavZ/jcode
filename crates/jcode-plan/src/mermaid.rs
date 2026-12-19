// Purpose: Generate a bounded Mermaid graph using scheduler status groups and sanitized labels.
// Invariants: Use distinct node identifiers, omit self edges and prefer unfinished tasks when truncating.
// Outbound module/file tree:
// crates/jcode-plan/src/mermaid.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/mermaid/tests.rs
// ├── crates/jcode-plan/src/model.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-plan/src/mermaid.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/mermaid/tests.rs
// ├── crates/jcode-tui-mermaid/examples/swarm_plan_stress.rs
// └── crates/jcode-tui/src/tui/swarm_plan_graph.rs
//! Mermaid flowchart source generation for a swarm plan's task DAG.
//!
//! Lives in `jcode-plan` (rather than the TUI) so every consumer renders the
//! same graph from the same logic: the TUI's inline plan-graph message, and
//! the renderer stress probe in `jcode-tui-mermaid`
//! (`examples/swarm_plan_stress.rs`) which feeds this exact output through the
//! real mermaid pipeline. Status classification reuses
//! [`summarize_plan_graph`], so node colors always agree with the scheduler's
//! view of ready/blocked/active/done/failed.
//!
//! This module only builds mermaid source; callers decide when to render it.

use crate::{PlanItem, summarize_plan_graph};
use std::collections::{HashMap, HashSet};

/// Max tasks drawn before the graph is truncated with a summary node.
/// Beyond this the diagram stops being readable at terminal cell sizes.
const MAX_GRAPH_NODES: usize = 30;
/// Max characters of task content shown per node label.
const MAX_LABEL_CHARS: usize = 42;
/// Max characters of the assignee suffix shown per node label.
const MAX_ASSIGNEE_CHARS: usize = 12;
/// Switch from top-down to left-right layout above this many drawn nodes.
/// TD squeezes wide graphs into horizontal slivers at terminal widths, while
/// LR stacks labels vertically where the transcript can scroll.
const LR_NODE_THRESHOLD: usize = 10;
/// Switch to left-right layout when any node has more incoming dependency
/// edges than this: wide fan-ins (gate nodes) force huge TD layouts.
const LR_FAN_IN_THRESHOLD: usize = 4;
/// Never use left-right layout when the longest dependency path exceeds
/// this: a deep chain in LR becomes one long horizontal row that fits the
/// terminal width as an unreadable few-pixel strip. TD lets chains flow
/// downward instead.
const LR_MAX_DEPTH: usize = 8;

/// Build mermaid flowchart source for a swarm plan, or `None` when the plan
/// is empty. Node styling encodes scheduler status (done/active/failed/
/// blocked/pending), gate nodes (`*::gate`) render as hexagons, and edges
/// follow `blocked_by` dependencies.
pub fn swarm_plan_mermaid(items: &[PlanItem]) -> Option<String> {
    if items.is_empty() {
        return None;
    }

    // Classify against the FULL plan (not just drawn nodes) with the same
    // logic the scheduler uses, so a queued task with unmet deps shows as
    // blocked rather than pending.
    let summary = summarize_plan_graph(items);
    let done: HashSet<&str> = summary.completed_ids.iter().map(String::as_str).collect();
    let failed: HashSet<&str> = summary.failed_ids.iter().map(String::as_str).collect();
    let active: HashSet<&str> = summary.active_ids.iter().map(String::as_str).collect();
    let blocked: HashSet<&str> = summary.blocked_ids.iter().map(String::as_str).collect();
    let class_of = |id: &str, status: &str| -> &'static str {
        if done.contains(id) {
            "done"
        } else if failed.contains(id) {
            "failed"
        } else if active.contains(id) {
            "active"
        } else if blocked.contains(id) {
            "blocked"
        } else {
            // Statuses outside the scheduler vocabulary (external plans can
            // inject arbitrary strings) keep their legacy visual mapping.
            match status {
                "in_progress" | "active" => "active",
                "cancelled" => "failed",
                _ => "pending",
            }
        }
    };

    // When the plan is over the cap, drop completed tasks first: they are the
    // least interesting nodes, and a long-running plan otherwise fills the
    // whole graph with stale green boxes while live work gets truncated.
    let shown: Vec<&PlanItem> = if items.len() <= MAX_GRAPH_NODES {
        items.iter().collect()
    } else {
        let mut keep: Vec<usize> = (0..items.len())
            .filter(|&i| !done.contains(items[i].id.as_str()))
            .take(MAX_GRAPH_NODES)
            .collect();
        if keep.len() < MAX_GRAPH_NODES {
            for (i, item) in items.iter().enumerate() {
                if done.contains(item.id.as_str()) {
                    keep.push(i);
                    if keep.len() == MAX_GRAPH_NODES {
                        break;
                    }
                }
            }
            keep.sort_unstable();
        }
        keep.into_iter().map(|i| &items[i]).collect()
    };

    // Mermaid-safe node ids. Distinct item ids can sanitize to the same node
    // id (`a-1` and `a_1` both become `t_a_1`), which mermaid silently merges
    // last-wins; suffix collisions so every drawn task stays visible.
    let mut node_ids: HashMap<&str, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    for item in &shown {
        if node_ids.contains_key(item.id.as_str()) {
            // Duplicate raw item id (invalid plan, but defend anyway): the
            // first occurrence wins the id; later duplicates merge.
            continue;
        }
        let mut id = node_id(&item.id);
        if !taken.insert(id.clone()) {
            let mut n = 2usize;
            loop {
                let candidate = format!("{id}_{n}");
                if taken.insert(candidate.clone()) {
                    id = candidate;
                    break;
                }
                n += 1;
            }
        }
        node_ids.insert(item.id.as_str(), id);
    }

    // Dependency edges, deduped, only between drawn nodes, no self-loops.
    let mut edges: Vec<(String, String)> = Vec::new();
    let mut seen_edges: HashSet<(String, String)> = HashSet::new();
    let mut fan_in: HashMap<&str, usize> = HashMap::new();
    for item in &shown {
        let Some(to) = node_ids.get(item.id.as_str()) else {
            continue;
        };
        for dep in &item.blocked_by {
            if dep == &item.id {
                continue;
            }
            let Some(from) = node_ids.get(dep.as_str()) else {
                continue;
            };
            let edge = (from.clone(), to.clone());
            if seen_edges.insert(edge.clone()) {
                *fan_in.entry(item.id.as_str()).or_default() += 1;
                edges.push(edge);
            }
        }
    }

    // Direction: TD reads best for small plans; larger plans or wide fan-ins
    // (deep-mode gates commonly collect 10+ deps) become unreadable slivers
    // in TD at terminal widths, so lay those out LR. Exceptions where LR is
    // strictly worse: deep chains (LR turns them into one long horizontal
    // row) and structureless flat lists (LR packs disconnected nodes into a
    // single row) both stay TD.
    let max_fan_in = fan_in.values().copied().max().unwrap_or(0);
    let depth = longest_path_len(&shown, &node_ids, &edges);
    let wants_lr = shown.len() > LR_NODE_THRESHOLD || max_fan_in > LR_FAN_IN_THRESHOLD;
    let chain_like = depth > LR_MAX_DEPTH;
    let flat_list = edges.is_empty();
    let direction = if wants_lr && !chain_like && !flat_list {
        "LR"
    } else {
        "TD"
    };
    let mut out = format!("flowchart {direction}\n");

    for item in &shown {
        let Some(id) = node_ids.get(item.id.as_str()) else {
            continue;
        };
        let class = class_of(&item.id, &item.status);
        let label = node_label(item, class);
        // Items with `<parent>::gate` ids (from older plans) render as
        // hexagons so they stand out from normal tasks.
        if item.id.ends_with("::gate") {
            out.push_str(&format!("    {id}{{{{\"{label}\"}}}}:::{class}\n"));
        } else {
            out.push_str(&format!("    {id}[\"{label}\"]:::{class}\n"));
        }
    }

    for (from, to) in &edges {
        out.push_str(&format!("    {from} --> {to}\n"));
    }

    let hidden = items.len().saturating_sub(shown.len());
    if hidden > 0 {
        out.push_str(&format!(
            "    more[\"…and {hidden} more tasks\"]:::pending\n"
        ));
        // Tie the summary node to the graph with a dashed edge so it does not
        // float disconnected in a corner of the layout.
        if let Some(last) = shown.last().and_then(|item| node_ids.get(item.id.as_str())) {
            out.push_str(&format!("    {last} -.-> more\n"));
        }
    }

    // Palette mirrors the swarm gallery status accents.
    out.push_str("    classDef done fill:#1d3a1d,stroke:#64c864,color:#a8e0a8\n");
    out.push_str("    classDef active fill:#3a321d,stroke:#ffc864,color:#ffe0a8\n");
    out.push_str("    classDef failed fill:#3a1d1d,stroke:#ff6464,color:#ffa8a8\n");
    out.push_str("    classDef blocked fill:#3a2a1d,stroke:#ffaa50,color:#ffd0a0\n");
    out.push_str("    classDef pending fill:#26262e,stroke:#8c8c96,color:#b4b4be\n");
    Some(out)
}

/// Longest path (in nodes) through the drawn dependency DAG, used by the
/// layout-direction heuristic. Iterative relaxation over the edge list keeps
/// it simple; drawn graphs are capped at [`MAX_GRAPH_NODES`], and cycles
/// terminate via the pass bound.
fn longest_path_len(
    shown: &[&PlanItem],
    node_ids: &HashMap<&str, String>,
    edges: &[(String, String)],
) -> usize {
    if shown.is_empty() {
        return 0;
    }
    let mut depth: HashMap<&str, usize> = node_ids.values().map(|id| (id.as_str(), 1)).collect();
    // At most N-1 relaxation passes are needed for a DAG of N nodes.
    for _ in 0..shown.len() {
        let mut changed = false;
        for (from, to) in edges {
            let from_depth = depth.get(from.as_str()).copied().unwrap_or(1);
            let to_depth = depth.entry(to.as_str()).or_insert(1);
            if from_depth + 1 > *to_depth {
                *to_depth = from_depth + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    depth.values().copied().max().unwrap_or(1)
}

/// A mermaid-safe node id derived from a plan item id.
fn node_id(raw: &str) -> String {
    let mut id: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if id.is_empty() {
        id.push('x');
    }
    // Mermaid ids must not start with a digit for some directives; prefix
    // uniformly so ids stay predictable.
    format!("t_{id}")
}

/// Node label: status glyph + truncated content + optional short assignee.
fn node_label(item: &PlanItem, class: &str) -> String {
    let glyph = match class {
        "done" => "✓",
        "active" => "▶",
        "failed" => "✗",
        "blocked" => "⏸",
        _ => "·",
    };
    let content = truncate_chars(&sanitize_label(&item.content), MAX_LABEL_CHARS);
    // Keep labels single-line plain text: HTML-ish line breaks (<br/>) are
    // not reliably supported by the Rust mermaid renderer's SVG output.
    match &item.assigned_to {
        Some(who) if !who.is_empty() => {
            format!("{glyph} {content} · @{}", short_assignee(who))
        }
        _ => format!("{glyph} {content}"),
    }
}

/// Compact an assignee for display: session ids like
/// `session_hamster_1783199147688_8fa34a84b95fe291` reduce to the friendly
/// animal name (`hamster`); anything else is truncated. Raw session ids are
/// half the label width and all look identical at a glance.
fn short_assignee(who: &str) -> String {
    let sanitized = sanitize_label(who);
    if let Some(rest) = sanitized.strip_prefix("session_") {
        let name = rest.split('_').next().unwrap_or(rest);
        if !name.is_empty() {
            return truncate_chars(name, MAX_ASSIGNEE_CHARS);
        }
    }
    truncate_chars(&sanitized, MAX_ASSIGNEE_CHARS)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        text.to_string()
    }
}

/// Strip characters that would break out of a mermaid quoted label.
///
/// Both quote characters are replaced with a typographic apostrophe: the
/// mermaid tokenizer treats an unbalanced `'` or `"` inside a quoted label as
/// a string delimiter and shatters the line into phantom nodes, which was the
/// primary cause of illegible real-world plan graphs.
fn sanitize_label(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '"' | '\'' => '’',
            '\n' | '\r' | '\t' => ' ',
            '[' | ']' | '{' | '}' => '(',
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests;
