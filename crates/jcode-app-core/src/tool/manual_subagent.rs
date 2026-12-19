// Purpose: Translate legacy manual subagent commands into spawn or wake messages.
// Invariants: Address an existing session directly and omit generic agent kinds when spawning.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/manual_subagent.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/manual_subagent.rs
// └── crates/jcode-app-core/src/tool/mod.rs
//! Translate the legacy user command into the shared swarm lifecycle.

use serde_json::{Value, json};

pub fn manual_subagent_input(
    prompt: &str,
    kind: &str,
    model: Option<&str>,
    session_id: Option<&str>,
) -> Value {
    if let Some(session_id) = session_id {
        return json!({"action":"message", "to_session":session_id,
            "message":prompt, "delivery":"wake"});
    }
    let label = prompt
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    let mut input = json!({"action":"spawn", "label":label, "prompt":prompt, "model":model});
    if !matches!(kind, "general" | "general-purpose") {
        input["agent"] = json!(kind);
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_subagent_spawns_or_wakes_the_existing_worker() {
        let spawn =
            manual_subagent_input("Review the current diff", "general", Some("model"), None);
        assert_eq!(spawn["action"], "spawn");
        assert_eq!(spawn["label"], "Review the current diff");
        assert_eq!(spawn["model"], "model");
        assert!(spawn.get("agent").is_none());
        assert_eq!(
            manual_subagent_input("check", "reviewer", None, None)["agent"],
            "reviewer"
        );
        let resume = manual_subagent_input("Also check the tests", "general", None, Some("worker"));
        assert_eq!(resume["action"], "message");
        assert_eq!(resume["to_session"], "worker");
        assert_eq!(resume["delivery"], "wake");
        assert_eq!(resume["message"], "Also check the tests");
    }
}
