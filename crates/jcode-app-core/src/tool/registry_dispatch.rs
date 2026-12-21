//! Purpose: Run tool calls through session admission, hooks and client approval before dispatch and apply feedback and output limits.
//! Invariants: Final admission uses the transformed input immediately before dispatch. The tool map read lock is released before hooks or execution.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/tool/registry_dispatch.rs
//! ├── crates/jcode-app-core/src/tool/client_approval.rs
//! ├── crates/jcode-app-core/src/tool/inflight.rs
//! ├── crates/jcode-app-core/src/tool/large_output.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/name_suggestions.rs
//! ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
//! ├── crates/jcode-app-core/src/tool/policy/session.rs
//! ├── crates/jcode-app-core/src/tool/registry_catalog.rs
//! ├── crates/jcode-app-core/src/tool/registry_lifecycle.rs
//! ├── crates/jcode-app-core/src/tool/registry_output.rs
//! ├── crates/jcode-app-core/src/tool/remote_exec.rs
//! ├── crates/jcode-app-core/src/tool/sdk.rs
//! ├── crates/jcode-app-core/src/tool/withheld_identity.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/runtime_activity.rs
//! ├── crates/jcode-base/src/util.rs
//! ├── crates/jcode-telemetry-core/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: jcode_selfdev_types [runtime]
//! ├── external: serde_json [runtime]
//! └── external: std [runtime]

use super::*;

impl Registry {
    pub async fn execute(&self, name: &str, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&ctx.session_id)?;
        // Mark this call in-flight for the whole execution so the missing
        // tool-output repair paths do not mistake a slow tool for an
        // interrupted one and inject a duplicate synthetic result. See
        // `tool::inflight`.
        let _in_flight = inflight::mark_tool_in_flight(&ctx.session_id, &ctx.tool_call_id);
        let tools = self.tools.read().await;
        let resolved_name = Self::resolve_tool_name_for_session(&ctx.session_id, name);
        remote_exec::sandbox::check(&ctx.session_id, resolved_name)?;
        let is_custom = sdk::custom(&ctx.session_id, resolved_name);
        anyhow::ensure!(
            creation_allows(&ctx.session_id, resolved_name),
            "Tool '{}' is not allowed by session creation policy",
            resolved_name
        );
        if is_custom && let Some(config) = sdk::config(&ctx.session_id) {
            let disabled = config.disabled.into_iter().collect();
            anyhow::ensure!(
                !self.tool_is_disabled(&disabled, resolved_name),
                "Tool '{}' is disabled",
                resolved_name
            );
        }
        // Enforce product separation here too: batch/subcalls dispatch through
        // the registry without going through Agent::validate_tool_allowed.
        if !is_custom
            && matches!(
                resolved_name,
                "selfdev" | "debug_socket" | "desktop_selfdev" | "jcode_docs"
            )
        {
            let desktop = ctx
                .working_dir
                .as_deref()
                .and_then(jcode_selfdev_types::desktop_repo_root)
                .is_some();
            if desktop && resolved_name == "jcode_docs" {
                anyhow::bail!(
                    "Tool 'jcode_docs' is disabled in Desktop self-development mode. Read the working tree documentation instead."
                );
            }
            if desktop && matches!(resolved_name, "selfdev" | "debug_socket") {
                anyhow::bail!(
                    "Tool '{}' targets Jcode CLI, not Desktop. Use 'desktop_selfdev'.",
                    resolved_name
                );
            }
            if !desktop && resolved_name == "desktop_selfdev" {
                anyhow::bail!("Tool 'desktop_selfdev' requires a Jcode Desktop source checkout.");
            }
        }
        self.admit_session_action(resolved_name, &input, &ctx, is_custom, false)?;
        let tool: Arc<dyn Tool> = if is_custom {
            Arc::new(sdk::CallbackTool(resolved_name.into()))
        } else if resolved_name == inline_html::NAME && inline_html::enabled(&ctx.session_id) {
            Arc::new(inline_html::InlineHtml)
        } else {
            match tools.get(resolved_name) {
                Some(tool) => tool.clone(),
                None => {
                    // List available tools so the model can recover instead of
                    // spiraling through hallucinated names like "ToolSearch" (#104).
                    let mut available: Vec<&str> = tools.keys().map(|k| k.as_str()).collect();
                    available.sort_unstable();
                    let suggestions = Self::closest_tool_names(name, &available);
                    let mut msg = format!("Unknown tool: {name}.");
                    if !suggestions.is_empty() {
                        msg.push_str(&format!(" Did you mean: {}?", suggestions.join(", ")));
                    }
                    msg.push_str(&format!(" Available tools: {}.", available.join(", ")));
                    return Err(anyhow::anyhow!(msg));
                }
            }
        };

        // Drop the lock before executing
        drop(tools);

        let working_dir = ctx
            .working_dir
            .as_ref()
            .map(|dir| dir.display().to_string());
        let mut input = crate::hooks::transform_tool_input(
            &ctx.session_id,
            working_dir.as_deref(),
            resolved_name,
            input,
        )
        .await;

        // User-configured pre_tool gate: external policy hook that can block
        // this call (exit 2 or JSON deny), rewrite its input, or attach
        // context for the model. Skipped entirely when not configured.
        let mut gate_context: Vec<String> = Vec::new();
        if let Some(hooks) = crate::hooks::prepare_hooks("pre_tool", working_dir.as_deref()) {
            let outcome = hooks
                .run_pre_tool_gate(
                    &ctx.session_id,
                    working_dir.as_deref(),
                    resolved_name,
                    &input.to_string(),
                )
                .await;
            gate_context = outcome.additional_context;
            if let Some(updated) = outcome.updated_input {
                input = updated;
            }
            if let crate::hooks::GateDecision::Block { mut reason } = outcome.decision {
                for context in &gate_context {
                    reason.push_str("\n\n[pre_tool context]\n");
                    reason.push_str(context);
                }
                let mut fields =
                    Self::tool_lifecycle_fields("blocked", name, resolved_name, &input, &ctx);
                fields.push(("block_reason".to_string(), reason.clone()));
                crate::logging::event_warn("TOOL_LIFECYCLE", fields);
                return Err(anyhow::anyhow!(
                    "Tool call blocked by pre_tool hook: {reason}"
                ));
            }
        }

        crate::logging::event_info(
            "TOOL_LIFECYCLE",
            Self::tool_lifecycle_fields("start", name, resolved_name, &input, &ctx),
        );

        let started_at = std::time::Instant::now();
        client_approval::admit(resolved_name, &input, &ctx, is_custom).await?;

        // Hooks, policy, telemetry and the context guard stay in the runtime.
        // Only the workspace side effect moves to the execution environment.
        // Re-read current restrictions after every awaited transformer and gate.
        // No await is permitted between this admission and dispatch.
        self.admit_session_action(resolved_name, &input, &ctx, is_custom, true)?;
        let result = if !is_custom && remote_exec::routes(resolved_name, &ctx.session_id) {
            remote_exec::execute(resolved_name, input.clone(), &ctx).await
        } else {
            tool.execute(input.clone(), ctx.clone()).await
        };
        let latency_ms = started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;

        crate::telemetry::record_tool_execution(resolved_name, &input, result.is_ok(), latency_ms);
        Self::fire_post_tool_hook(resolved_name, &input, &ctx, &result, latency_ms);

        let mut output = match result {
            Ok(output) => output,
            Err(error) => {
                let mut fields =
                    Self::tool_lifecycle_fields("error", name, resolved_name, &input, &ctx);
                fields.push(("elapsed_ms".to_string(), latency_ms.to_string()));
                fields.push(("error".to_string(), crate::util::format_error_chain(&error)));
                crate::logging::event_warn("TOOL_LIFECYCLE", fields);
                if gate_context.is_empty() || error.is::<remote_exec::UnknownToolOutcome>() {
                    return Err(error);
                }
                return Err(anyhow::anyhow!(
                    "{error:#}\n\n[pre_tool context]\n{}",
                    gate_context.join("\n")
                ));
            }
        };

        for context in &gate_context {
            if !output.output.is_empty() && !output.output.ends_with('\n') {
                output.output.push('\n');
            }
            output.output.push_str("\n[pre_tool context]\n");
            output.output.push_str(context);
        }
        Self::apply_post_tool_feedback(resolved_name, &input, &ctx, latency_ms, &mut output).await;

        // Context overflow guard: check if this output would push us over the limit
        // Opt in with the flag, or by repeating a call that was just withheld.
        let call_key = withheld_call_key(resolved_name, &input);
        let accepted =
            accepts_large_output(&input) | take_repeated_withheld_call(&ctx.session_id, call_key);
        let already_marked = output.output.starts_with(OUTPUT_WITHHELD_MARKER);
        output = self.guard_context_overflow(name, output, accepted).await;
        if !already_marked && output.output.starts_with(OUTPUT_WITHHELD_MARKER) {
            remember_withheld_call(&ctx.session_id, call_key);
        }

        let mut fields = Self::tool_lifecycle_fields("done", name, resolved_name, &input, &ctx);
        fields.push(("elapsed_ms".to_string(), latency_ms.to_string()));
        fields.push(("output_bytes".to_string(), output.output.len().to_string()));
        fields.push((
            "output_chars".to_string(),
            output.output.chars().count().to_string(),
        ));
        fields.push(("image_count".to_string(), output.images.len().to_string()));
        crate::logging::event_info("TOOL_LIFECYCLE", fields);

        Ok(output)
    }
}
