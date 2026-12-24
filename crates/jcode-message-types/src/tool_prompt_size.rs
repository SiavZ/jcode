// Purpose: Build eager or deferred tool definitions and estimate compact prompt size without cloning schemas.
// Invariants: Count escaped UTF-8 bytes for name, description and schema. Exclude the deferred flag and divide each tool estimate by four.
// Outbound module/file tree:
// crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-message-types/src/tool_prompt_size_tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/overload.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/tool_prompt_size_tests.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// └── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
//! Count prompt-visible tool JSON without cloning schemas.
use serde_json::Value;

/// Tool definition advertised to model providers.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    /// Prompt-visible text sent to the model by provider adapters.
    /// Approximate prompt cost: description.len() / 4. Use
    /// ToolDefinition::description_token_estimate() when reviewing tool bloat.
    pub description: String,
    pub input_schema: serde_json::Value,
    /// Provider-native deferred loading. A deferred definition is sent in the
    /// request's tool catalog but stays out of the cached system-prompt prefix;
    /// it becomes callable only once a [`crate::ContentBlock::ToolReference`] for it
    /// appears in the conversation. Adding or removing deferred definitions
    /// therefore never invalidates the provider prompt cache. Providers without
    /// native support drop deferred definitions and reference blocks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub defer_loading: bool,
}

impl ToolDefinition {
    /// Construct an eagerly loaded definition.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: serde_json::Value,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            defer_loading: false,
        }
    }

    /// Mark this definition as deferred (see [`ToolDefinition::defer_loading`]).
    pub fn deferred(mut self) -> Self {
        self.defer_loading = true;
        self
    }

    /// Eager definitions only: what enters the cached prompt prefix.
    pub fn eager(defs: &[ToolDefinition]) -> Vec<ToolDefinition> {
        defs.iter().filter(|d| !d.defer_loading).cloned().collect()
    }

    /// Serialized size of the full tool definition payload sent to providers.
    pub fn prompt_chars(&self) -> usize {
        prompt_chars(self)
    }

    /// Approximate prompt-token cost of this tool's top-level description.
    ///
    /// This uses jcode's standard chars/4 heuristic, matching other token
    /// budget estimates in the codebase.
    pub fn description_token_estimate(&self) -> usize {
        estimate_tokens(&self.description)
    }

    /// Approximate prompt-token cost of the full tool definition payload.
    pub fn prompt_token_estimate(&self) -> usize {
        self.prompt_chars() / 4
    }

    pub fn aggregate_prompt_chars(defs: &[ToolDefinition]) -> usize {
        defs.iter().map(Self::prompt_chars).sum()
    }

    pub fn aggregate_prompt_token_estimate(defs: &[ToolDefinition]) -> usize {
        defs.iter().map(Self::prompt_token_estimate).sum()
    }
}

fn estimate_tokens(s: &str) -> usize {
    const APPROX_CHARS_PER_TOKEN: usize = 4;
    s.len() / APPROX_CHARS_PER_TOKEN
}

fn prompt_chars(tool: &ToolDefinition) -> usize {
    b"{\"name\":,\"description\":,\"input_schema\":}".len()
        + string_chars(&tool.name)
        + string_chars(&tool.description)
        + value_chars(&tool.input_schema)
}

// Count string escaping directly. Schema counting below reuses Value's Display,
// preserving the compact serializer's escaping and number formatting.
fn string_chars(value: &str) -> usize {
    2 + value
        .chars()
        .map(|ch| match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{08}' | '\u{0c}' => 2,
            '\u{00}'..='\u{1f}' => 6,
            _ => ch.len_utf8(),
        })
        .sum::<usize>()
}

fn value_chars(value: &Value) -> usize {
    struct ByteCount(usize);

    impl std::fmt::Write for ByteCount {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 += text.len();
            Ok(())
        }
    }

    // Keep serialization inside serde_json's existing Display implementation.
    // A generic io::Write serializer or a local recursive walk is significantly
    // slower in the selfdev profile, where serde_json itself is optimized.
    let mut count = ByteCount(0);
    match std::fmt::write(&mut count, format_args!("{value}")) {
        Ok(()) => count.0,
        // Preserve the previous Display failure behavior without introducing
        // a new panic site. Value serialization normally cannot fail.
        Err(_) => value.to_string().len(),
    }
}

#[cfg(test)]
#[path = "tool_prompt_size_tests.rs"]
mod candidate_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn legacy_chars(tool: &ToolDefinition) -> usize {
        json!({"name": tool.name, "description": tool.description,
            "input_schema": tool.input_schema})
        .to_string()
        .len()
    }

    #[test]
    fn exact_legacy_prompt_bytes_and_tokens_without_schema_clones() {
        for schema in [
            json!(null),
            json!(true),
            json!(-123.25),
            json!("\n\"界🦀"),
            json!([1, "\\", false]),
            json!({"type":"object", "properties":{"escaped\"key":{"enum":["界", "\n", "\u{0000}"]}}}),
        ] {
            let mut tool = ToolDefinition::new("a\"\\\n界", "description\t🦀", schema);
            for deferred in [false, true] {
                tool.defer_loading = deferred;
                let expected = legacy_chars(&tool);
                assert_eq!(tool.prompt_chars(), expected);
                assert_eq!(tool.prompt_token_estimate(), expected / 4);
            }
            tool.input_schema = json!({"changed": "after construction"});
            assert_eq!(tool.prompt_chars(), legacy_chars(&tool));
        }
    }

    #[test]
    fn exact_count_matches_every_control_byte_and_numeric_boundaries() {
        let controls: String = (0..=127).map(char::from).collect();
        let strings = [controls, "界🦀/\u{2028}\u{2029}".repeat(50), String::new()];
        for text in strings {
            assert_eq!(
                string_chars(&text),
                serde_json::to_string(&text).unwrap().len()
            );
            let schema =
                json!({text.clone(): [text, i64::MIN, u64::MAX, -0.0, 1e-300, 1e300, {}, []]});
            assert_eq!(
                value_chars(&schema),
                serde_json::to_vec(&schema).unwrap().len()
            );
            let tool = ToolDefinition::new("", "", schema);
            assert_eq!(tool.prompt_chars(), legacy_chars(&tool));
        }
        for scalar in [json!(null), json!(false), json!(true), json!([]), json!({})] {
            assert_eq!(
                value_chars(&scalar),
                serde_json::to_vec(&scalar).unwrap().len()
            );
        }
    }

    #[test]
    #[ignore = "comparative tool accounting benchmark"]
    fn benchmark_tool_prompt_accounting() {
        use std::{hint::black_box, time::Instant};
        let schema = json!({"type":"object", "properties": (0..256)
            .map(|n| (format!("field{n}"), json!({"type":"string", "description":"long schema description \"界\n".repeat(16)})))
            .collect::<serde_json::Map<String, serde_json::Value>>()});
        let tool = ToolDefinition::new("benchmark", "description", schema);
        let expected = legacy_chars(&tool);
        assert_eq!(tool.prompt_chars(), expected);
        let start = Instant::now();
        for _ in 0..100 {
            black_box(legacy_chars(black_box(&tool)));
        }
        let legacy = start.elapsed();
        let start = Instant::now();
        for _ in 0..100 {
            black_box(tool.prompt_chars());
        }
        let counted = start.elapsed();
        eprintln!(
            "tool prompt accounting no-schema-clone: legacy={legacy:?} counted={counted:?} ratio={:.2}x",
            legacy.as_secs_f64() / counted.as_secs_f64()
        );
    }
}
