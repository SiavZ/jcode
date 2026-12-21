// Purpose: Evaluate escape routes, recovery paths, decision budgets and minimum keystroke costs.
// Invariants: Count weighted transitions and enforce a bounded path from every failure node to a settled state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph/tests.rs
use super::{Edge, EdgeId, NodeId, graph, node_props};
use std::collections::{BTreeMap, BTreeSet};

/// A violated structural property, with enough detail to fix it.
#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub invariant: &'static str,
    pub detail: String,
}

/// Check every structural property the onboarding graph must satisfy.
///
/// This is the payoff of writing the graph down: these are the bugs that used
/// to be found by users, checked here in microseconds instead.
pub fn check_invariants() -> Vec<Violation> {
    let edges = graph();
    let mut violations = Vec::new();

    let out_edges =
        |node: NodeId| -> Vec<Edge> { edges.iter().copied().filter(|e| e.from == node).collect() };

    for node in NodeId::all() {
        let props = node_props(node);
        let outs = out_edges(node);

        // 1. No dead ends: a non-terminal node the user can sit on must have a
        //    way forward, or they are stuck with no keystroke that helps.
        if !props.is_terminal && outs.is_empty() {
            violations.push(Violation {
                invariant: "no_dead_ends",
                detail: format!("{} is non-terminal with no outgoing edge", node.label()),
            });
        }

        // 2. Every failure node recovers. "Restart jcode" is not a recovery, so
        //    we require an edge that either retries or hands off to a fix.
        if props.is_failure {
            let recovers = outs.iter().any(|e| {
                matches!(
                    e.edge,
                    EdgeId::RetryOtherMethod | EdgeId::HandOffToAgent | EdgeId::LoginOk
                )
            });
            if !recovers {
                violations.push(Violation {
                    invariant: "failures_recover",
                    detail: format!("{} offers no retry or hand-off edge", node.label()),
                });
            }
        }

        // 3. Every interactive screen needs a real forward action. Neither a
        //    bypass nor an automatic outcome like LoginFail counts.
        if !props.is_terminal
            && !props.is_transient
            && node != NodeId::Start
            && !outs.iter().any(|e| !e.is_escape && e.keystrokes > 0)
        {
            violations.push(Violation {
                invariant: "forward_action",
                detail: format!("{} has no non-skip forward action", node.label()),
            });
        }
        // Only degraded routes can skip. The provider picker's explicit Skip
        // is DeclineSignIn, not a silent bypass of a guided screen.
        if !matches!(node, NodeId::EnvBlocked | NodeId::CredRejected)
            && outs.iter().any(|e| e.edge == EdgeId::Skip)
        {
            violations.push(Violation {
                invariant: "no_guided_skip",
                detail: format!("{} has an implicit skip edge", node.label()),
            });
        }

        // 4. Reachability: every node except the virtual Start must be
        //    reachable, otherwise it is dead code that will rot.
        if node != NodeId::Start && !props.is_legacy && !edges.iter().any(|e| e.to == node) {
            violations.push(Violation {
                invariant: "reachable",
                detail: format!("{} is unreachable from any node", node.label()),
            });
        }
        // A legacy node that became reachable again is no longer legacy, and
        // silently keeping the exemption would hide a real screen from every
        // other invariant.
        if props.is_legacy && edges.iter().any(|e| e.to == node) {
            violations.push(Violation {
                invariant: "legacy_stays_unreachable",
                detail: format!(
                    "{} is marked legacy but something now routes into it; drop the flag",
                    node.label()
                ),
            });
        }

        // 5. Progress: no self-loop, which would be a retry with no visible
        //    state change. This is the shape of the two-day OpenAI retry loop.
        if outs.iter().any(|e| e.to == node) {
            violations.push(Violation {
                invariant: "progress",
                detail: format!(
                    "{} has a self-loop (retry with no state change)",
                    node.label()
                ),
            });
        }
    }

    // 6. Bounded work: from every node the user can sit on, a ready or terminal
    //    state must be reachable, and within a small keystroke budget.
    const MAX_KEYSTROKES_TO_SETTLED: u32 = 4;
    for node in NodeId::all() {
        if node_props(node).is_terminal {
            continue;
        }
        match min_keystrokes_to(node, &edges, |n| {
            let p = node_props(n);
            p.is_ready || p.is_terminal
        }) {
            None => violations.push(Violation {
                invariant: "bounded_work",
                detail: format!("{} cannot reach a ready or terminal state", node.label()),
            }),
            Some(cost) if cost > MAX_KEYSTROKES_TO_SETTLED => violations.push(Violation {
                invariant: "bounded_work",
                detail: format!(
                    "{} needs {cost} keystrokes to settle (budget {MAX_KEYSTROKES_TO_SETTLED})",
                    node.label()
                ),
            }),
            Some(_) => {}
        }
    }

    // 7. Edge vocabulary is closed and unambiguous: two edges out of the same
    //    node may not share an EdgeId, or a trace could not be replayed.
    let mut seen: BTreeSet<(NodeId, EdgeId)> = BTreeSet::new();
    for e in &edges {
        if !seen.insert((e.from, e.edge)) {
            violations.push(Violation {
                invariant: "deterministic_edges",
                detail: format!(
                    "{} has two edges labelled {}, so a trace is ambiguous",
                    e.from.label(),
                    e.edge.label()
                ),
            });
        }
    }

    // 8. Forced decisions are budgeted. A decision node with no timeout default
    //    stops the flow until the user answers, so each one is real friction on
    //    the critical path. Failure nodes are exempt: after something went
    //    wrong, asking is correct, and auto-picking would be worse.
    //    The serverless account chooser is the fourth, shown once per install.
    const MAX_FORCED_DECISIONS: usize = 4;
    let forced: Vec<&'static str> = NodeId::all()
        .into_iter()
        .filter(|&node| {
            let p = node_props(node);
            p.is_decision && !p.has_default && !p.is_failure
        })
        .map(NodeId::label)
        .collect();
    if forced.len() > MAX_FORCED_DECISIONS {
        violations.push(Violation {
            invariant: "forced_decision_budget",
            detail: format!(
                "{} forced decisions on the happy path (budget {MAX_FORCED_DECISIONS}): {}",
                forced.len(),
                forced.join(", ")
            ),
        });
    }

    violations
}

/// Minimum keystrokes from `start` to the nearest node satisfying `is_goal`.
///
/// Bellman-Ford style relaxation: the graph is tiny, and this stays correct if
/// someone later adds a cycle (which the invariants permit as long as it makes
/// visible progress).
pub fn min_keystrokes_to<F: Fn(NodeId) -> bool>(
    start: NodeId,
    edges: &[Edge],
    is_goal: F,
) -> Option<u32> {
    let mut best: BTreeMap<NodeId, u32> = BTreeMap::new();
    best.insert(start, 0);
    let mut changed = true;
    while changed {
        changed = false;
        for e in edges {
            if let Some(&cost) = best.get(&e.from) {
                let next = cost + e.keystrokes;
                if best.get(&e.to).is_none_or(|&existing| next < existing) {
                    best.insert(e.to, next);
                    changed = true;
                }
            }
        }
    }
    best.iter()
        .filter(|(node, _)| is_goal(**node))
        .map(|(_, &cost)| cost)
        .min()
}
