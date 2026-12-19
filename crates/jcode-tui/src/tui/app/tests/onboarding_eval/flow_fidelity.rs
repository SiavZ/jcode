// Purpose: Compare real key transitions, phase mappings and reachability with the authored graph.
// Invariants: Every modeled phase needs a real counterpart and live entry nodes must be reachable.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── external: crossterm [test]
// └── external: std [test]
use super::*;

/// Tier 0 fidelity: drive the REAL app through authored edges and confirm the
/// transitions the Tier 1 table assumes actually happen. If production changes,
/// this fails and forces the table to be updated.
#[test]
fn onboarding_eval_fidelity_real_transitions() {
    with_temp_jcode_home(|| {
        // Edge: an authenticated start lands on the action-only choice.
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow();
        assert!(
            matches!(
                app.onboarding_phase(),
                Some(OnboardingPhase::StartChoice { .. })
            ),
            "authenticated startup must rest on StartChoice"
        );

        // Edge: LoginOpenAi decline ('n') -> terminal Done, login still required
        // (the decline path; reaches_ready=false in the table).
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            };
        }
        assert!(app.handle_onboarding_continue_prompt_key(crossterm::event::KeyCode::Char('n')));
        assert!(
            app.onboarding_phase().is_none(),
            "decline must reach a terminal (Done) phase"
        );

        // Edge: recovery Login{import:None} + Enter -> opens the provider picker
        // (1 keystroke decision, as the table assumes for manual login).
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        assert!(app.handle_onboarding_continue_prompt_key(crossterm::event::KeyCode::Enter));
        assert!(
            app.inline_interactive_state.is_some(),
            "recovery Login + Enter must open the provider picker"
        );
    });
}

/// Tier 5 fidelity: the flow GRAPH must match the REAL state machine. We drive
/// the real app to a phase and assert `phase_to_node` classifies it onto the
/// node the graph models, and that every graph node is reachable from Start.
/// This is the anti-drift guarantee for the path-efficiency tier: if the real
/// transitions diverge from the modeled edges, this fails.
#[test]
fn onboarding_eval_graph_fidelity() {
    with_temp_jcode_home(|| {
        // Real transition: authenticated begin -> StartChoice.
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow();
        if let Some(phase) = app.onboarding_phase() {
            assert_eq!(phase_to_node(phase), GraphNode::StartChoice);
            assert!(node_props(phase_to_node(phase)).is_ready);
        }

        // Real transition: LoginOpenAi decline -> Done (a terminal, not-ready
        // node). Confirms the LoginOpenAi->Done edge models a real path.
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            };
        }
        assert!(app.handle_onboarding_continue_prompt_key(crossterm::event::KeyCode::Char('n')));
        assert!(
            app.onboarding_phase().is_none(),
            "decline reaches terminal Done"
        );

        // Every graph node maps back from at least one real phase (except the
        // virtual Start), so the node set isn't inventing screens.
        let phases = all_onboarding_phases();
        let mapped: std::collections::HashSet<GraphNode> =
            phases.iter().map(|(_, p)| phase_to_node(p)).collect();
        for node in [
            GraphNode::LoginOpenAi,
            GraphNode::LoginImport,
            GraphNode::LoginRecovery,
            GraphNode::Serverless,
            GraphNode::ModelSelect,
            GraphNode::ContinuePrompt,
            GraphNode::StartChoice,
            GraphNode::Suggestions,
            GraphNode::Done,
        ] {
            assert!(
                mapped.contains(&node),
                "graph node {node:?} has no backing real phase"
            );
        }

        // Every live entry node is reachable from Start via the edges.
        // (`ContinuePrompt` is intentionally excluded: it is a retained
        // compat phase that the live flow no longer routes into from Start -
        // it opens the start choice directly - so it has outgoing edges but
        // no Start-reachable inbound edge, which is faithful to production.)
        let edges = flow_edges();
        for n in [
            GraphNode::LoginOpenAi,
            GraphNode::LoginImport,
            GraphNode::ModelSelect,
            GraphNode::StartChoice,
            GraphNode::Suggestions,
            GraphNode::Done,
        ] {
            assert!(
                min_keystrokes_to(GraphNode::Start, &edges, |m| m == n).is_some(),
                "graph node {n:?} is unreachable from Start"
            );
        }
    });
}
