// Purpose: Model real onboarding transitions and compute least-cost paths, latency and dead ends.
// Invariants: Map every phase explicitly and distinguish reaching readiness from a terminal exit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 5: path-efficiency over a REAL flow graph.
//
// Tier 1 counts keystrokes along authored happy paths; this tier builds the
// flow as a graph (nodes = onboarding phases + a virtual Start, edges = the
// authored transitions with their keystroke cost) and derives structural
// efficiency properties that per-path counting cannot see:
//
//   * min_vs_actual_path  - for each entry scenario, the authored default path
//     vs the graph-shortest route to a ready state (excess keystrokes).
//   * first_input_latency - keystrokes a user spends before the first real
//     action (a pure intro screen would push this above 0).
//   * irreducible_decisions - decisions with no timeout/auto default, i.e. ones
//     the user is forced to answer to proceed.
//   * dead_end_screens    - non-terminal nodes with no forward transition.
//   * cycle_freedom       - the flow graph is a DAG (no accidental loops).
//
// Anti-drift: `phase_to_node` is a wildcard-free match over `OnboardingPhase`,
// so a new phase fails to compile until it is placed in the graph.
// ---------------------------------------------------------------------------

/// A node in the onboarding flow graph. `Start` is a virtual entry point; every
/// other node corresponds to a real `OnboardingPhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum GraphNode {
    Start,
    LoginOpenAi,
    LoginImport,
    LoginRecovery,
    Serverless,
    ModelSelect,
    ContinuePrompt,
    StartChoice,
    Suggestions,
    Done,
}

/// Anti-drift map: every real phase lands on exactly one graph node. No `_`
/// arm, so a new `OnboardingPhase` variant fails to compile here until placed.
pub(super) fn phase_to_node(phase: &OnboardingPhase) -> GraphNode {
    match phase {
        OnboardingPhase::LoginOpenAi { .. } => GraphNode::LoginOpenAi,
        OnboardingPhase::Login { import: Some(_) } => GraphNode::LoginImport,
        OnboardingPhase::Login { import: None } => GraphNode::LoginRecovery,
        OnboardingPhase::Serverless { .. } => GraphNode::Serverless,
        OnboardingPhase::ModelSelect => GraphNode::ModelSelect,
        OnboardingPhase::ContinuePrompt { .. } => GraphNode::ContinuePrompt,
        OnboardingPhase::StartChoice { .. } => GraphNode::StartChoice,
        OnboardingPhase::Suggestions => GraphNode::Suggestions,
        OnboardingPhase::Done => GraphNode::Done,
    }
}

/// Per-node structural properties used by the path-efficiency metrics.
pub(super) struct NodeProps {
    /// The user must make a Yes/No or pick choice here.
    is_decision: bool,
    /// A timeout/auto default exists, so the user is NOT forced to answer.
    has_default: bool,
    /// Reaching this node means onboarding succeeded (user can type a prompt).
    pub(super) is_ready: bool,
    /// No further onboarding transitions leave this node (it is an exit).
    is_terminal: bool,
}

pub(super) fn node_props(n: GraphNode) -> NodeProps {
    use GraphNode::*;
    match n {
        Start => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: false,
            is_terminal: false,
        },
        // Forced Yes/No: there is no timeout default on the OpenAI sign-in prompt.
        LoginOpenAi => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
        },
        // Import review auto-commits the highlighted choice on DECISION_TIMEOUT.
        LoginImport => NodeProps {
            is_decision: true,
            has_default: true,
            is_ready: false,
            is_terminal: false,
        },
        // Recovery fallback: a single Enter opens the provider picker.
        LoginRecovery => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
        },
        // Optional account offer: Esc/Skip continues without it.
        Serverless => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
        },
        // Transient: auto-advances, the user never chooses here.
        ModelSelect => NodeProps {
            is_decision: false,
            has_default: true,
            is_ready: false,
            is_terminal: false,
        },
        // Continue prompt auto-opens the resume menu on timeout (default Yes).
        ContinuePrompt => NodeProps {
            is_decision: true,
            has_default: true,
            is_ready: false,
            is_terminal: false,
        },
        // Choosing either action reaches a ready session.
        StartChoice => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: true,
            is_terminal: false,
        },
        Suggestions => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: true,
            is_terminal: true,
        },
        Done => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: false,
            is_terminal: true,
        },
    }
}

/// One directed transition in the flow graph.
pub(super) struct Edge {
    from: GraphNode,
    to: GraphNode,
    /// In-TUI keystrokes to traverse this edge on the default path.
    keystrokes: u32,
}

/// The authored flow graph. Each edge is a real transition the onboarding code
/// can take. Kept faithful to the entry paths in `entry_paths()` and the real
/// transitions exercised by `onboarding_eval_fidelity_real_transitions`.
pub(super) fn flow_edges() -> Vec<Edge> {
    use GraphNode::*;
    vec![
        // Entry routing from the virtual Start (zero-cost: chosen by detected
        // environment, not by a keystroke).
        Edge {
            from: Start,
            to: LoginOpenAi,
            keystrokes: 0,
        },
        Edge {
            from: Start,
            to: LoginImport,
            keystrokes: 0,
        },
        Edge {
            from: Start,
            to: ModelSelect,
            keystrokes: 0,
        },
        // OpenAI sign-in: Yes -> (browser OAuth) -> Suggestions; No -> Done.
        Edge {
            from: LoginOpenAi,
            to: StartChoice,
            keystrokes: 1,
        },
        Edge {
            from: LoginOpenAi,
            to: Done,
            keystrokes: 1,
        },
        // Import review: accept/decline each candidate, then suggestions. A
        // failed/declined import drops to the recovery fallback.
        Edge {
            from: LoginImport,
            to: StartChoice,
            keystrokes: 1,
        },
        Edge {
            from: LoginImport,
            to: LoginRecovery,
            keystrokes: 1,
        },
        // Recovery: Enter opens the provider picker, ending at suggestions.
        Edge {
            from: LoginRecovery,
            to: StartChoice,
            keystrokes: 1,
        },
        // Serverless account offer (first run only). Skip is one key.
        Edge {
            from: LoginOpenAi,
            to: Serverless,
            keystrokes: 1,
        },
        Edge {
            from: LoginImport,
            to: Serverless,
            keystrokes: 1,
        },
        Edge {
            from: LoginRecovery,
            to: Serverless,
            keystrokes: 1,
        },
        Edge {
            from: Serverless,
            to: ModelSelect,
            keystrokes: 1,
        },
        // Transient model-select auto-advances with no keystroke.
        Edge {
            from: ModelSelect,
            to: StartChoice,
            keystrokes: 0,
        },
        // The two actions either enter the normal blank-session suggestions or
        // finish onboarding while launching the suggested review.
        Edge {
            from: StartChoice,
            to: Suggestions,
            keystrokes: 1,
        },
        Edge {
            from: StartChoice,
            to: Done,
            keystrokes: 1,
        },
        // Continue prompt: Yes -> resume picker; No -> suggestions.
        Edge {
            from: ContinuePrompt,
            to: StartChoice,
            keystrokes: 1,
        },
        Edge {
            from: ContinuePrompt,
            to: Suggestions,
            keystrokes: 1,
        },
    ]
}

/// Dijkstra over keystroke cost: minimum keystrokes from `start` to the nearest
/// node satisfying `is_goal`. Returns None if no goal is reachable.
pub(super) fn min_keystrokes_to<F: Fn(GraphNode) -> bool>(
    start: GraphNode,
    edges: &[Edge],
    is_goal: F,
) -> Option<u32> {
    use std::collections::HashMap;
    let mut best: HashMap<GraphNode, u32> = HashMap::new();
    best.insert(start, 0);
    // Small graph: relax to a fixed point (Bellman-Ford style) instead of a heap.
    let mut changed = true;
    while changed {
        changed = false;
        for e in edges {
            if let Some(&du) = best.get(&e.from) {
                let nd = du + e.keystrokes;
                if best.get(&e.to).map(|&d| nd < d).unwrap_or(true) {
                    best.insert(e.to, nd);
                    changed = true;
                }
            }
        }
    }
    best.iter()
        .filter(|(n, _)| is_goal(**n))
        .map(|(_, &d)| d)
        .min()
}

/// True if the directed flow graph contains no cycle (is a DAG).
fn graph_is_acyclic(edges: &[Edge]) -> bool {
    use std::collections::{HashMap, HashSet};
    let mut adj: HashMap<GraphNode, Vec<GraphNode>> = HashMap::new();
    let mut nodes: HashSet<GraphNode> = HashSet::new();
    for e in edges {
        adj.entry(e.from).or_default().push(e.to);
        nodes.insert(e.from);
        nodes.insert(e.to);
    }
    // 0 = unvisited, 1 = on stack, 2 = done.
    let mut state: HashMap<GraphNode, u8> = HashMap::new();
    fn dfs(
        n: GraphNode,
        adj: &std::collections::HashMap<GraphNode, Vec<GraphNode>>,
        state: &mut std::collections::HashMap<GraphNode, u8>,
    ) -> bool {
        state.insert(n, 1);
        if let Some(succ) = adj.get(&n) {
            for &m in succ {
                match state.get(&m).copied().unwrap_or(0) {
                    1 => return false, // back-edge -> cycle
                    0 => {
                        if !dfs(m, adj, state) {
                            return false;
                        }
                    }
                    _ => {}
                }
            }
        }
        state.insert(n, 2);
        true
    }
    for &n in &nodes {
        if state.get(&n).copied().unwrap_or(0) == 0 && !dfs(n, &adj, &mut state) {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy)]
pub(super) struct Tier5Metrics {
    /// Weighted excess keystrokes (authored default path vs graph shortest) to
    /// reach a ready state, summed over entry scenarios.
    pub(super) excess_keystrokes: f64,
    /// Worst-case keystrokes before the first real action across entry paths.
    pub(super) first_input_latency: u32,
    /// Count of decisions on common paths that cannot be defaulted away.
    pub(super) irreducible_decisions: u32,
    /// Non-terminal nodes with no outgoing transition.
    pub(super) dead_end_screens: u32,
    /// The flow graph is a DAG.
    pub(super) acyclic: bool,
}

/// Map an entry path (from `entry_paths`) to its graph entry node, by its first
/// authored step's phase label. Wildcard-free over the known labels.
fn entry_node_for(path: &Path) -> GraphNode {
    match path.steps.first().map(|s| s.phase) {
        Some("LoginOpenAi") => GraphNode::LoginOpenAi,
        Some("Login{import}") => GraphNode::LoginImport,
        Some("Login{recovery}") => GraphNode::LoginRecovery,
        Some("Suggestions") => GraphNode::Suggestions,
        Some("StartChoice") => GraphNode::StartChoice,
        Some("ContinuePrompt") => GraphNode::ContinuePrompt,
        // ModelSelect/Done never lead an entry path; default to Start so an
        // unexpected label is conservatively treated as full-path overhead.
        _ => GraphNode::Start,
    }
}

pub(super) fn tier5_metrics() -> Tier5Metrics {
    let edges = flow_edges();
    let paths = entry_paths();

    // ---- min_vs_actual_path: excess keystrokes per ready-reaching path ----
    let mut excess = 0.0;
    let mut latency = 0u32;
    for p in &paths {
        let m = path_metrics(p);
        if !m.reaches_ready {
            continue;
        }
        let entry = entry_node_for(p);
        let min =
            min_keystrokes_to(entry, &edges, |n| node_props(n).is_ready).unwrap_or(m.keystrokes);
        excess += (m.keystrokes.saturating_sub(min) as f64) * p.weight;

        // first_input_latency: keystrokes spent on steps before the first
        // decision step (a pure intro screen with keystrokes>0 would count).
        let mut pre = 0u32;
        for s in &p.steps {
            if s.is_decision {
                break;
            }
            pre += s.keystrokes;
        }
        latency = latency.max(pre);
    }

    // ---- irreducible_decisions: decision nodes a user must answer ----
    let irreducible = [
        GraphNode::LoginOpenAi,
        GraphNode::LoginImport,
        GraphNode::LoginRecovery,
        GraphNode::ContinuePrompt,
        GraphNode::StartChoice,
    ]
    .into_iter()
    .filter(|&n| {
        let p = node_props(n);
        p.is_decision && !p.has_default
    })
    .count() as u32;

    // ---- dead_end_screens: non-terminal nodes with no outgoing edge ----
    let all_nodes = [
        GraphNode::Start,
        GraphNode::LoginOpenAi,
        GraphNode::LoginImport,
        GraphNode::LoginRecovery,
        GraphNode::Serverless,
        GraphNode::ModelSelect,
        GraphNode::ContinuePrompt,
        GraphNode::StartChoice,
        GraphNode::Suggestions,
        GraphNode::Done,
    ];
    let dead_ends = all_nodes
        .into_iter()
        .filter(|&n| {
            let p = node_props(n);
            let has_out = edges.iter().any(|e| e.from == n);
            !p.is_terminal && !has_out
        })
        .count() as u32;

    Tier5Metrics {
        excess_keystrokes: excess,
        first_input_latency: latency,
        irreducible_decisions: irreducible,
        dead_end_screens: dead_ends,
        acyclic: graph_is_acyclic(&edges),
    }
}

/// Tunable Tier 5 weights for the meta sensitivity analysis.
#[derive(Clone, Copy)]
struct Tier5Weights {
    per_excess_keystroke: f64,
    per_latency_keystroke: f64,
    per_irreducible_decision: f64,
    per_dead_end: f64,
    has_cycle: f64,
}

impl Default for Tier5Weights {
    fn default() -> Self {
        Self {
            per_excess_keystroke: 12.0,
            per_latency_keystroke: 10.0,
            // Some forced decisions are legitimate (you must choose to log in),
            // so this is a gentle nudge, not a heavy penalty.
            per_irreducible_decision: 4.0,
            per_dead_end: 25.0,
            has_cycle: 30.0,
        }
    }
}

pub(super) fn tier5_score(m: &Tier5Metrics) -> f64 {
    tier5_score_w(m, &Tier5Weights::default())
}

fn tier5_score_w(m: &Tier5Metrics, w: &Tier5Weights) -> f64 {
    let mut score = 100.0;
    score -= m.excess_keystrokes * w.per_excess_keystroke;
    score -= (m.first_input_latency as f64) * w.per_latency_keystroke;
    score -= (m.irreducible_decisions as f64) * w.per_irreducible_decision;
    score -= (m.dead_end_screens as f64) * w.per_dead_end;
    if !m.acyclic {
        score -= w.has_cycle;
    }
    score.clamp(0.0, 100.0)
}
