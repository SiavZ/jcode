//! Purpose: Reapply explicit run account proofs after session restore and before the first prompt.
use super::*;
pub async fn run_single_message_command(
    choice: &crate::cli::provider_init::ProviderChoice,
    model: Option<&str>,
    resume_session: Option<&str>,
    effort: Option<&str>,
    prompt: impl Into<RunPrompt>,
    (emit_json, emit_ndjson): (bool, bool),
    account_pins: &std::collections::BTreeMap<String, crate::provider::AccountPin>,
) -> Result<()> {
    let provider = crate::cli::provider_init::init_provider_for_run(
        choice,
        model,
        emit_json || emit_ndjson,
        account_pins,
    )
    .await?;
    // `jcode run --account`: this run only; the stored default is unchanged.

    // Older model caches contain names but no account-scoped speed capabilities.
    // Hydrate those before the first headless request so an unsupported saved
    // tier cannot slip through the backward-compatible unknown-catalog path.
    if provider.model_capabilities_need_refresh()
        && let Err(error) = provider.prefetch_models().await
    {
        crate::logging::warn(&format!(
            "Could not refresh model capabilities before headless run: {error}"
        ));
    }
    let registry = crate::tool::Registry::new(provider.clone()).await;
    // Load MCP servers from ~/.jcode/mcp.json so headless `jcode run` has the
    // same `mcp__*` tools as interactive/server sessions. This is non-blocking:
    // `register_mcp_tools` advertises cached tool schemas synchronously (so the
    // first locked tool snapshot already contains MCP tools, for zero
    // prompt-cache miss) and connects in the background (connect-on-first-call).
    // For a short single-message run, startup latency is unchanged.
    // (#390, #206 Phase 2)
    if run_command_mcp_enabled() {
        registry.register_mcp_tools(None, None, None).await;
        // Cold-cache gap: when a configured MCP server has no cached schema yet
        // (first ever use, or reconfigured), advertise-early registers nothing
        // for it, and a single-turn `jcode run` locks its tool snapshot before
        // the background connection finishes, so the model would never see those
        // tools. Long-lived sessions recover on a later turn, but `jcode run`
        // has no later turn. So, only when the cache is cold for some configured
        // server, briefly wait for the first connection to register tools before
        // the agent runs. Warm runs skip this entirely and stay instant. (#390)
        wait_for_cold_cache_mcp_tools(&registry).await;
    }
    let mut agent = crate::agent::Agent::new(provider.clone(), registry);
    if let Err(error) = restore_agent_session_if_requested(&mut agent, resume_session)
        .and_then(|()| agent.apply_startup_account_pins(account_pins, model))
    {
        agent.mark_closed();
        return Err(error);
    }

    if let Some(effort) = effort
        && let Err(error) = agent.set_reasoning_effort(effort)
    {
        agent.mark_closed();
        return Err(error.context(format!("Could not set reasoning effort to {effort:?}")));
    }

    run_single_message_with_agent(&mut agent, provider, prompt.into(), emit_json, emit_ndjson).await
}
