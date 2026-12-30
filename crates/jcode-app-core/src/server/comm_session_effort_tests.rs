// Purpose: Compare explicit, configured and inherited effort and automatic spawn mode.
// Invariants: Prioritize explicit effort and defer automatic mode to the configured launch policy.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_effort_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// └── crates/jcode-config-types/src/lib_agents_defaults.rs
#[test]
fn swarm_spawn_effort_prefers_explicit_then_config_pin_then_inherit() {
    use super::super::resolve_swarm_spawn_effort;

    assert_eq!(resolve_swarm_spawn_effort(None, None, None), None);
    assert_eq!(
        resolve_swarm_spawn_effort(Some(""), Some(""), Some("")),
        None
    );
    for (request, config, parent, expected) in [
        (Some("low"), Some("medium"), Some("high"), "low"),
        (None, Some("medium"), Some("high"), "medium"),
        (Some("  "), Some(" medium "), None, "medium"),
        (None, None, Some("high"), "high"),
        (Some(""), Some(" "), Some(" xhigh "), "xhigh"),
        (None, None, Some("none"), "none"),
    ] {
        assert_eq!(
            resolve_swarm_spawn_effort(request, config, parent).as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn per_call_auto_spawn_mode_defers_to_configured_mode() {
    use super::super::resolve_swarm_spawn_mode;
    use crate::config::SwarmSpawnMode::{Auto, Headless, Inline, Visible};

    // A model passing `auto` must not override an inline config with a
    // visible-terminal attempt (workers opened outside VS Code).
    assert_eq!(resolve_swarm_spawn_mode(Some(Auto), Inline), Inline);
    assert_eq!(resolve_swarm_spawn_mode(Some(Auto), Headless), Headless);
    assert_eq!(resolve_swarm_spawn_mode(None, Inline), Inline);
    // A configured `auto` keeps its visible-then-headless behavior.
    assert_eq!(resolve_swarm_spawn_mode(Some(Auto), Auto), Auto);
    assert_eq!(resolve_swarm_spawn_mode(None, Auto), Auto);
    // Explicit concrete modes still win over config.
    assert_eq!(resolve_swarm_spawn_mode(Some(Visible), Inline), Visible);
    assert_eq!(resolve_swarm_spawn_mode(Some(Headless), Visible), Headless);
    assert_eq!(resolve_swarm_spawn_mode(Some(Inline), Visible), Inline);
}
