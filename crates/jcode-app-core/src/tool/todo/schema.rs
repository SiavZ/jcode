// Purpose: Build the model-facing todo tool JSON schema for phases, add, update and cancel routes.
// Invariants: Item fields are described once on add, update stays an open object with rename_to, and phase items refer to add.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo/schema.rs
// ├── crates/jcode-tool-core/src/lib.rs
// └── external: serde_json [runtime]
use serde_json::{Value, json};

pub(super) fn parameters_schema() -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "intent": crate::tool::intent_schema_property(),
            "future_work": {
                "type": "array",
                "description": super::future::GUIDANCE,
                "items": {"type":"object", "required":["name","relevance"], "additionalProperties":false,
                    "properties": {"name":{"type":"string","minLength":1}, "relevance":{"type":"string","enum":["requested","necessary","related","optional"]}}}
            },
            "update": {
                "type": "array",
                "description": "Patch by name with fields as in add; omitted fields stay unchanged.",
                "items": {
                    "type": "object",
                    "required": ["name"],
                    "properties": {"name": {"type": "string", "minLength": 1}},
                    "additionalProperties": true
                }
            },
            "add": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "status", "priority", "confidence"],
                    "additionalProperties": true
                }
            },
            "cancel": {
                "type": "array", "description": "Withdraw and archive why.",
                "items": {"type": "object", "additionalProperties": false, "required": ["name", "reason"], "properties": {"name": {"type": "string", "minLength": 1}, "reason": {"type": "string", "minLength": 1}}}
            },
            "todos": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "status", "priority", "confidence"],
                    "properties": {
                        "name": {
                            "type": "string",
                            "minLength": 1,
                            "description": "Unique task name, ideally under 40 characters."
                        },
                        "description": {
                            "type": "string"
                        },
                        "waiting_on": {
                            "type": ["object", "null"],
                            "description": "Pause while this session's background/await_members tasks run; wakes on completion. null clears.",
                            "required": ["ids", "reason"],
                            "additionalProperties": false,
                            "properties": {
                                "ids": {"type": "array", "items": {"type": "string"}},
                                "reason": {"type": "string"}
                            }
                        },
                        "requires_user_auth": {
                            "type": ["object", "null"],
                            "description": "Pause until the user completes an authentication you have no access to, such as a login, 2FA prompt, or credential. Approvals, decisions, retries, and waits on other agents (use waiting_on) do not qualify; a todo with neither pause stays yours to continue. null clears.",
                            "required": ["reason"],
                            "additionalProperties": false,
                            "properties": {
                                "reason": {"type": "string", "minLength": 1}
                            }
                        },
                        "status": {
                            "type": "string",
                            "enum": ["pending", "in_progress", "completed"]
                        },
                        "priority": {
                            "type": "string"
                        },
                        "lane": {
                            "type": "string"
                        },
                        "phase": {
                            "type": "integer",
                            "minimum": 1
                        },
                        "confidence": {
                            "type": "string",
                            "enum": ["speculative", "plausible", "validated", "verified"],
                            "description": "Evidence that the task can be completed correctly."
                        },
                        "completion_confidence": {
                            "type": "string",
                            "enum": ["speculative", "plausible", "validated", "verified"],
                            "description": "Evidence of completion; completed items only."
                        },
                    }
                }
            },
            "plan": {
                "type": "object",
                "description": "Send initially and when understanding changes.",
                "required": ["user_intention", "understands_user_intent"],
                "properties": {
                    "title": {
                        "type": "string",
                        "description": "Session name, 2-5 specific words. Set when creating the plan."
                    },
                    "user_intention": {
                        "type": "string"
                    },
                    "understands_user_intent": {
                        "type": "string",
                        "enum": ["uncertain", "partial", "clear"]
                    }
                }
            },
            "goals": {
                "type": "array",
                "description": "Assess honestly by group; omitted groups are retained.",
                "items": {
                    "type": "object",
                    "required": ["closed_feedback_loop", "feedback_loop", "feedback_loop_relevance", "feedback_loop_coverage", "feedback_loop_traceability", "delivery_state"],
                    "properties": {
                        "group": {
                            "type": "string",
                            "description": "Omit/null for ungrouped."
                        },
                        "closed_feedback_loop": {
                            "type": "string",
                            "enum": ["absent", "weak", "usable", "strong", "closed"],
                            "description": "How much correctness the feedback loop can verify itself."
                        },
                        "feedback_loop": {
                            "type": "string",
                            "description": "Concrete check for each requirement."
                        },
                        "feedback_loop_relevance": {
                            "type": "string",
                            "enum": ["indirect", "synthetic", "representative", "acceptance_blocked", "acceptance_aligned"],
                            "description": "indirect: inspection/proxy; synthetic: mocks/custom harness; representative: real interfaces, partial workflow; acceptance_blocked: real workflow attempted but externally blocked; acceptance_aligned: real build/test/user workflow passed, never substitutes only."
                        },
                        "feedback_loop_coverage": {
                            "type": "string",
                            "enum": ["narrow", "main_paths", "edge_and_integration_paths"]
                        },
                        "feedback_loop_traceability": {
                            "type": "string",
                            "enum": ["unmapped", "partial", "complete"],
                            "description": "Requirements/outputs mapped to checks and observed results."
                        },
                        "delivery_state": {
                            "type": "string",
                            "enum": ["undelivered", "partially_delivered", "delivered"],
                            "description": "Requested outcome delivered to the user, not internal progress or tests."
                        },
                        "verification_state": {
                            "type": "string",
                            "enum": ["unchecked", "checked_in_isolation", "checked_end_to_end"]
                        },
                        "difficulty": {
                            "type": "string",
                            "enum": ["trivial", "routine", "involved", "complex", "hard", "expert", "research", "open_ended"]
                        },
                        "autonomy": {
                            "type": "string",
                            "enum": ["requested_only", "necessary_followthrough", "proactive", "stewardship"]
                        },
                        "iteration_maturity": {
                            "type": "string",
                            "enum": ["not_started", "exploring", "improving", "plateau_unproven", "outcome_reached", "constraints_exhausted", "plateau_confirmed", "budget_exhausted"]
                        },
                        "stopping_evidence": {
                            "type": "string",
                            "description": "Observed evidence supporting iteration_maturity."
                        },
                        "cannot_complete": {
                            "type": "string",
                            "description": "Why this goal is genuinely impossible; stops work on its todos. Not for failures you can retry or work around. Empty string clears."
                        }
                    }
                }
            }
        }
    });
    // Patch additions accept the same fields as full todos, plus an
    // insertion position. Keep their declarations in sync for providers
    // that require every `required` entry to appear in `properties`.
    schema["properties"]["todos"]["items"]["properties"]["lane_dependencies"] = json!({
        "type": ["array", "null"], "minItems": 1, "uniqueItems": true,
        "items": {"type": "string", "minLength": 1},
        "description": "Earlier-phase prerequisite task names. Updates whole lane; null restores phase barrier."
    });
    schema["properties"]["todos"]["items"]["properties"]["lane_owner"] = json!({
        "type": "string", "enum": ["self", "worker"],
        "description": "Who runs the lane. worker: a swarm worker auto-spawns when the lane is ready. Updates whole lane."
    });
    let mut add_properties = schema["properties"]["todos"]["items"]["properties"].clone();
    add_properties["after"] = json!({
        "type": "string",
        "description": "Insert after this task name."
    });
    // update repeats no item fields: it takes the same ones as add, and
    // listing them a third time cost ~230 tokens on every request. The
    // price is that an open item makes this tool ineligible for OpenAI
    // strict mode, so field names and types are checked here instead.
    schema["properties"]["update"]["items"]["properties"]["rename_to"] = json!({
        "type": "string",
        "description": "New unique name; preserves identity and dependencies."
    });
    // Like update, phase items refer to add rather than repeating its
    // fields. Runtime validation rejects unknown fields and membership.
    let item = json!({
        "type": "object",
        "required": ["name", "status", "priority", "confidence"],
        "properties": {
            "name": {"type": "string", "minLength": 1},
            "status": {"type": "string", "enum": add_properties["status"]["enum"]},
            "priority": {"type": "string"},
            "confidence": {"type": "string", "enum": add_properties["confidence"]["enum"]}
        },
        "additionalProperties": true
    });
    schema["properties"]["add"]["items"]["properties"] = add_properties;
    schema["properties"]["add"]["items"]["additionalProperties"] = json!(false);
    if let Some(properties) = schema["properties"].as_object_mut() {
        properties.remove("todos");
    }
    schema["properties"]["phases"] = json!({
        "type": "array",
        "description": "Replace plan ([] clears). Then use update/add/cancel. Phases are sequential, lanes parallel, items ordered.",
        "items": {"type": "object", "required": ["phase", "lanes"], "additionalProperties": false,
            "properties": {"phase": {"type": "integer", "minimum": 1}, "lanes": {
                "type": "array", "minItems": 1, "items": {"type": "object", "required": ["lane", "items"], "additionalProperties": false,
                    "properties": {"lane": {"type": "string", "minLength": 1, "description": "Short name for this workstream's work, e.g. parser. Not a placeholder like main."}, "dependencies": {
                        "type": ["array", "null"], "minItems": 1, "uniqueItems": true,
                        "items": {"type": "string", "minLength": 1},
                        "description": "Earlier-phase prerequisite task names; replaces phase barrier. Omit/null for normal ordering."
                    }, "owner": {
                        "type": "string", "enum": ["self", "worker"],
                        "description": "Lane owner, default self. worker: auto-spawn a swarm worker when ready; no launch call."
                    }, "items": {"type": "array", "minItems": 1, "items": item}}
                }
            }}}
    });
    schema["properties"]["add"]["description"] = json!("Specify phase/lane or inherit from after.");
    // Item fields repeat across phases, add, and update, and every word is
    // paid on every request. Describe them once, on add (the superset),
    // and point the other two routes at it.
    let phase_items = &mut schema["properties"]["phases"]["items"]["properties"]["lanes"]["items"]
        ["properties"]["items"];
    phase_items["description"] = json!("See add.");
    schema
}
