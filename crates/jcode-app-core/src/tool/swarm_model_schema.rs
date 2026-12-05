use super::*;

pub(super) fn apply_swarm_model_policy(schema: &mut Value, agents: &crate::config::AgentsConfig) {
    let Some(properties) = schema["properties"].as_object_mut() else {
        crate::logging::error(
            "Cannot apply swarm model policy: schema properties are not an object",
        );
        return;
    };
    // Plain string: names live on disk per project, so listing them would make
    // the shared schema unstable. An unknown name errors with the valid ones.
    properties.insert(
        "agent".to_string(),
        json!({"type": "string", "description": "spawn: agent profile name (.jcode/agents/<name>.md)."}),
    );
    if !agents.swarm_model_selection || agents.swarm_model_allowlist.is_empty() {
        properties.remove("model");
    } else {
        properties.insert(
            "model".to_string(),
            json!({
                "type": "string",
                "enum": agents.swarm_model_allowlist,
                "description": "Exact user-allowlisted route; omit for configured default."
            }),
        );
    }
}
