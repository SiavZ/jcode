// Purpose: Exercise child policy snapshots and re-registration under SDK and parent restrictions.
// Invariants: Intersect all ceilings, union denials and keep absent and empty allowlists distinct.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/policy/inherited_policy_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// └── external: std [test]
use super::*;

#[test]
fn child_snapshot_attenuates_all_ceilings_and_unions_denials() {
    let id = "inherited-policy-all-ceilings";
    POLICIES.write().unwrap().insert(
        id.into(),
        SessionToolPolicy {
            allowed_tools: Some(HashSet::from(["read".into(), "bash".into(), "mcp".into()])),
            additional_allowlists: vec![HashSet::from([
                "read".into(),
                "bash".into(),
                "mcp__safe__echo".into(),
            ])],
            disabled_tools: HashSet::from(["write".into()]),
            grant: Some(PolicyGrant::new(
                Some(HashSet::from(["read".into(), "mcp".into()])),
                HashSet::from(["edit".into()]),
            )),
            ..Default::default()
        },
    );
    let child = inherited_tool_restriction(id).unwrap();
    assert_eq!(
        child.tools,
        Some(vec!["mcp__safe__echo".into(), "read".into()])
    );
    assert_eq!(child.disallowed_tools, vec!["edit", "write"]);
    clear_session_tool_policy(id);
}

#[test]
fn child_snapshot_keeps_none_empty_and_unrepresentable_constraints_distinct() {
    for (suffix, allowed) in [
        ("none", None),
        ("empty", Some(HashSet::new())),
        (
            "constrained",
            Some(HashSet::from(["Bash(git push *)".into()])),
        ),
    ] {
        let id = format!("inherited-policy-{suffix}");
        let registration = register_session_tool_policy(&id, allowed.clone(), HashSet::new());
        let snapshot = inherited_tool_restriction(&id).unwrap();
        assert_eq!(snapshot.tools.is_none(), allowed.is_none());
        assert_eq!(
            snapshot.tools.as_ref().map(Vec::len),
            allowed.as_ref().map(HashSet::len)
        );
        let mut child = None;
        let mut denied = HashSet::new();
        apply_tool_restriction(&mut child, &mut denied, Some(&snapshot));
        assert_eq!(child, allowed);
        if suffix != "none" {
            assert!(!tool_name_is_allowed(child.as_ref().unwrap(), "bash"));
        }
        drop(registration);
        clear_session_tool_policy(&id);
    }
}

#[test]
fn hosted_swarm_child_cannot_escape_sdk_or_parent_denials_after_reregistration() {
    let parent = "hosted-child-restrictive-parent";
    let child = "hosted-child-restrictive-child";
    POLICIES.write().unwrap().insert(
        parent.into(),
        SessionToolPolicy {
            allowed_tools: Some(HashSet::from(["read".into(), "bash".into(), "mcp".into()])),
            additional_allowlists: vec![HashSet::from(["read".into(), "mcp__safe__echo".into()])],
            disabled_tools: HashSet::from(["write".into()]),
            grant: Some(PolicyGrant::new(
                None,
                HashSet::from(["mcp__safe__echo".into()]),
            )),
            ..Default::default()
        },
    );
    let original = register_session_tool_policy(child, None, HashSet::new());
    restrict_swarm_child(parent, child).unwrap();
    let successor = register_session_tool_policy(child, None, HashSet::new());
    drop(original);
    assert_eq!(
        session_tool_policy_allows_tool_for_test(child, "read"),
        Some(true)
    );
    for name in ["write", "bash", "mcp__safe__echo", "mcp__other__call"] {
        assert_eq!(
            session_tool_policy_allows_tool_for_test(child, name),
            Some(false),
            "{name}"
        );
    }
    drop(successor);
    clear_session_tool_policy(parent);
}
