// Purpose: Map alternate inbox, messaging, directory and task verbs onto canonical swarm actions.
// Invariants: Trim and fold case for alias matching while returning unknown inputs unchanged.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate_helpers_01.rs
// └── none
/// Map common action synonyms/typos to the canonical swarm action name. Models
/// frequently invent near-miss verbs (e.g. `inbox` for reading messages, `send`
/// for `message`), which previously produced an "Unknown action" error. Unknown
/// inputs are returned unchanged so the normal validation path still reports them.
pub(super) fn canonical_swarm_action(action: &str) -> &str {
    match action.trim().to_ascii_lowercase().as_str() {
        "inbox" | "messages" | "check_messages" | "read_messages" | "read_inbox" => "read",
        "send" | "msg" | "send_message" => "message",
        // `dm` was its own action; `message` with `to_session` is identical,
        // so route it there (one way to talk to an agent).
        "dm" | "dm_session" | "direct_message" | "whisper" => "message",
        "broadcast_all" | "announce" => "broadcast",
        "agents" | "members" | "list_agents" | "list_members" | "roster" => "list",
        "swarms" | "list_swarm" | "swarm_list" => "list_swarms",
        "label_swarm" | "name_swarm" | "rename_swarm" | "set_label" => "set_swarm_label",
        "models" | "model_list" | "list_model" | "list_providers" | "list_routes" => "list_models",
        "plan" | "status_plan" => "plan_status",
        "assign" => "assign_task",
        "kill" | "terminate" => "stop",
        _ => action,
    }
}
