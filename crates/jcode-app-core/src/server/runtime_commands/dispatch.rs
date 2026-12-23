// Purpose: Dispatch structured runtime requests, background cancellation, native tasks and quota snapshots.
// Invariants: Validate arguments before mutation, scope task cancellation to the session and avoid implicit inference.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/server/runtime_commands_helpers_01.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory_agent.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// └── crates/jcode-app-core/src/server/runtime_commands/tests.rs
use super::*;

pub(in crate::server) fn boolean_action(
    args: &[String],
    current: bool,
    toggle_empty: bool,
) -> Result<Option<bool>> {
    match args {
        [] if toggle_empty => Ok(Some(!current)),
        [] => Ok(None),
        [arg] => match arg.to_ascii_lowercase().as_str() {
            "status" | "show" => Ok(None),
            "on" | "enable" | "enabled" => Ok(Some(true)),
            "off" | "disable" | "disabled" => Ok(Some(false)),
            "toggle" => Ok(Some(!current)),
            _ => bail!("Expected on, off, toggle, or status"),
        },
        _ => bail!("Expected at most one argument"),
    }
}

/// Stop one of this session's background tasks, as `bg cancel` does.
pub(in crate::server) async fn background_cancel(
    session_id: &str,
    args: &[String],
) -> Result<(Value, String)> {
    let [task_id] = args else {
        bail!("Usage: background_cancel <task_id>");
    };
    let manager = crate::background::global();
    let cancelled = manager.cancel_for_session(task_id, session_id).await?;
    let message = if cancelled {
        format!("Stopped background task {task_id}")
    } else {
        format!("Background task {task_id} is not running")
    };
    Ok((json!({"task_id": task_id, "cancelled": cancelled}), message))
}

/// Native task controls use the session's provider handle, never its busy Agent lock.
pub(in crate::server) async fn provider_tasks(
    provider: Option<std::sync::Arc<dyn crate::provider::Provider>>,
    args: &[String],
) -> Result<(Value, String)> {
    let provider = provider.ok_or_else(|| anyhow::anyhow!("Session provider is unavailable"))?;
    match args {
        [] => Ok((
            serde_json::to_value(provider.native_tasks().await?)?,
            String::new(),
        )),
        [action, task_id, run_id] if action == "stop" => {
            provider.stop_native_task(task_id, run_id).await?;
            Ok((json!({"task_id":task_id}), "Stop requested".into()))
        }
        _ => bail!("Usage: provider_tasks [stop <task_id> <run_id>]"),
    }
}

pub(in crate::server) async fn execute(
    agent: &mut Agent,
    command: RuntimeCommand,
    args: &[String],
    swarm_enabled: bool,
    swarm_data: Value,
) -> Result<(Value, String)> {
    let config = crate::config::Config::load();
    let data = match command {
        RuntimeCommand::Agent => return agent_profile(agent, args),
        RuntimeCommand::Review | RuntimeCommand::Judge | RuntimeCommand::Subagent => {
            let role = match command {
                RuntimeCommand::Review => "review",
                RuntimeCommand::Judge => "judge",
                _ => "swarm",
            };
            let (explicit_model, label, requested) = role_args(args, role)?;
            let prompt = match command {
                RuntimeCommand::Review => format!(
                    "Independently review the current working tree changes. Inspect the diff, correctness, regressions, security and tests. Report concrete findings with file references. Do not edit files. User focus: {requested}"
                ),
                RuntimeCommand::Judge => format!(
                    "Independently judge the current implementation against the user request. Inspect actual changes and verification evidence, identify unmet acceptance criteria and missing tests. Do not edit files. User focus: {requested}"
                ),
                _ if requested.trim().is_empty() => bail!("Usage: /subagent <task>"),
                _ => requested,
            };
            let global = match command {
                RuntimeCommand::Review => config.autoreview.model.clone(),
                RuntimeCommand::Judge => config.autojudge.model.clone(),
                _ => agent.subagent_model().or(config.agents.swarm_model.clone()),
            };
            let model = explicit_model.or_else(|| {
                agent
                    .session_for_split()
                    .effective_agent_model(role, global)
            });
            let output = agent
                .registry()
                .execute(
                    "swarm",
                    json!({"action": "spawn", "label": label, "prompt": prompt, "model": model}),
                    crate::tool::ToolContext {
                        session_id: agent.session_id().into(),
                        message_id: crate::id::new_id("msg"),
                        tool_call_id: crate::id::new_id("call"),
                        working_dir: agent.working_dir().map(std::path::PathBuf::from),
                        stdin_request_tx: None,
                        graceful_shutdown_signal: None,
                        execution_mode: crate::tool::ToolExecutionMode::Direct,
                    },
                )
                .await?;
            let metadata = output
                .metadata
                .ok_or_else(|| anyhow::anyhow!("Spawn returned no structured session metadata"))?;
            return Ok((
                json!({"spawned_session_id": metadata["session_id"], "role": role, "model": model}),
                output.output,
            ));
        }
        RuntimeCommand::ProviderTestCoverage => {
            let report = if args.is_empty() {
                let (coverage, path) = crate::live_tests::load_coverage(None)?;
                let summary = crate::live_tests::strict_live_provider_model_coverage_summary(
                    &coverage,
                    path.display().to_string(),
                );
                crate::live_tests::format_strict_live_provider_model_coverage_summary(&summary, 0)
            } else {
                let model = if args.len() > 1 {
                    args[1..].join(" ")
                } else {
                    agent.provider_model()
                };
                crate::live_tests::format_provider_test_coverage_report(&args[0], &model, None)
            };
            return Ok((
                json!({"report": report, "source": "persisted_verification"}),
                report,
            ));
        }
        RuntimeCommand::RefreshModelList
        | RuntimeCommand::Continue
        | RuntimeCommand::ResumeAll
        | RuntimeCommand::ServerReload => {
            bail!("Command must be routed through the server control handler")
        }
        RuntimeCommand::Skills => {
            status_only(args)?;
            agent.registry().skills().write().await.reload_global()?;
            let data = agent.runtime_skills_snapshot();
            return Ok((data.clone(), skills_report(&data)));
        }
        RuntimeCommand::Mcp => {
            let session_id = agent.session_id().to_string();
            let working_dir = agent.working_dir().map(std::path::PathBuf::from);
            return mcp(&agent.registry(), &session_id, working_dir.as_deref(), args).await;
        }
        RuntimeCommand::Context => {
            status_only(args)?;
            agent.runtime_context_snapshot().await
        }
        RuntimeCommand::Info => {
            status_only(args)?;
            json!({"session_id": agent.session_id(), "working_dir": agent.working_dir(),
                "provider": agent.provider_name(), "model": agent.provider_model(),
                "reasoning_effort": agent.provider_reasoning_effort(),
                "context_window": agent.provider_context_window(),
                "last_usage": agent.last_usage(), "token_usage_totals": agent.token_usage_totals(),
                "memory_enabled": agent.memory_enabled(), "swarm_enabled": swarm_enabled,
                "autoreview_enabled": agent.autoreview_enabled().unwrap_or(config.autoreview.enabled),
                "autojudge_enabled": agent.autojudge_enabled().unwrap_or(config.autojudge.enabled),
                "subagent_model": agent.subagent_model(), "transport": agent.provider_handle().transport(),
                "service_tier": agent.provider_handle().service_tier()})
        }
        RuntimeCommand::Cache => {
            match args {
                [] => {}
                [arg] if matches!(arg.as_str(), "stats" | "status" | "show") => {}
                [arg] if matches!(arg.as_str(), "extend" | "1h" | "5m") => {
                    crate::config::Config::set_anthropic_cache_ttl_1h(arg != "5m")?;
                }
                _ => bail!(
                    "Usage: /cache [stats|status|extend|1h|5m]. Cache eviction/prewarming is not available through this runtime API."
                ),
            }
            json!({"anthropic_cache_ttl": if crate::provider::anthropic::is_cache_ttl_1h() { "1h" } else { "5m" },
                "setting_scope": "Anthropic, subsequent requests only", "provider": agent.provider_name(),
                "last_usage": agent.last_usage(), "token_usage_totals": agent.token_usage_totals(),
                "expiry": null, "expiry_available": false})
        }
        RuntimeCommand::Memory => {
            if args == ["extract"] {
                if !agent.memory_enabled() {
                    bail!("Memory is disabled for this session");
                }
                let transcript = agent.build_transcript_for_extraction();
                if transcript.len() < 200 {
                    bail!("Not enough transcript for memory extraction");
                }
                crate::memory_agent::trigger_final_extraction_with_dir(
                    transcript,
                    agent.session_id().into(),
                    agent.working_dir().map(str::to_string),
                );
                return Ok((
                    json!({"scheduled": true}),
                    "Memory extraction scheduled, not yet completed.".into(),
                ));
            }
            if let Some(enabled) = boolean_action(args, agent.memory_enabled(), true)? {
                agent.set_memory_enabled(enabled);
                if !enabled {
                    crate::memory::clear_pending_memory(agent.session_id());
                }
            }
            json!({"enabled": agent.memory_enabled(), "activity": agent.debug_memory_profile(), "pipeline_active": crate::memory_agent::is_active()})
        }
        RuntimeCommand::Swarm => {
            status_only(args)?;
            json!({"enabled": swarm_enabled, "default_enabled": config.features.swarm, "members": swarm_data})
        }
        RuntimeCommand::Agents => {
            let (global, args) = match args.split_first() {
                Some((scope, rest)) if matches!(scope.as_str(), "global" | "default") => {
                    (true, rest)
                }
                _ => (false, args),
            };
            match args {
                [] => {}
                [arg]
                    if matches!(
                        arg.as_str(),
                        "show" | "status" | "swarm" | "review" | "judge" | "memory" | "ambient"
                    ) => {}
                [target, model] => {
                    let model = if model == "default" {
                        None
                    } else {
                        Some(model.clone())
                    };
                    if global {
                        crate::config::Config::set_agent_model_default(target, model.as_deref())?;
                    } else {
                        agent.set_agent_model_override(target, model)?;
                    }
                }
                _ => bail!(
                    "Usage: /agents [global] [swarm|review|judge|memory|ambient] [model|inherit]."
                ),
            }
            let config = crate::config::Config::load();
            json!({"scope": if global { "global" } else { "session" }, "defaults": {"swarm": config.agents.swarm_model, "memory": config.agents.memory_model, "review": config.autoreview.model, "judge": config.autojudge.model, "ambient": config.ambient.model}, "overrides": agent.runtime_agent_model_overrides(), "models": agent.available_models_for_switching()})
        }
        RuntimeCommand::SubagentModel => {
            match args {
                [] => {}
                [arg] if matches!(arg.as_str(), "status" | "show") => {}
                [model] => agent.set_subagent_model(if model == "default" {
                    None
                } else {
                    Some(model.clone())
                })?,
                _ => bail!("Usage: /subagent-model [show|inherit|model]"),
            }
            json!({"model": agent.subagent_model(), "configured_default": config.agents.swarm_model, "inherit_model": agent.provider_model()})
        }
        RuntimeCommand::Autoreview => {
            let current = agent
                .autoreview_enabled()
                .unwrap_or(config.autoreview.enabled);
            if let Some(enabled) = boolean_action(args, current, false)? {
                agent.set_autoreview_enabled(enabled)?;
            }
            json!({"enabled": agent.autoreview_enabled().unwrap_or(config.autoreview.enabled), "default_enabled": config.autoreview.enabled})
        }
        RuntimeCommand::Autojudge => {
            let current = agent
                .autojudge_enabled()
                .unwrap_or(config.autojudge.enabled);
            if let Some(enabled) = boolean_action(args, current, false)? {
                agent.set_autojudge_enabled(enabled)?;
            }
            json!({"enabled": agent.autojudge_enabled().unwrap_or(config.autojudge.enabled), "default_enabled": config.autojudge.enabled})
        }
        RuntimeCommand::Transport => {
            let provider = agent.provider_handle();
            match args {
                [] => {}
                [arg] if matches!(arg.as_str(), "status" | "show") => {}
                [transport] if matches!(transport.as_str(), "auto" | "https" | "websocket") => {
                    provider.set_transport(transport)?
                }
                _ => bail!("Usage: /transport [status|auto|https|websocket]"),
            }
            json!({"transport": provider.transport(), "provider": provider.display_name()})
        }
        RuntimeCommand::Fast => {
            let provider = agent.provider_handle();
            let current = provider.service_tier();
            let action = match args {
                [] => Some(if current.as_deref() == Some("priority") {
                    "off"
                } else {
                    "priority"
                }),
                [arg] if matches!(arg.as_str(), "status" | "show") => None,
                [arg] if matches!(arg.as_str(), "on" | "fast" | "priority") => Some("priority"),
                [arg] if matches!(arg.as_str(), "ultra" | "ultrafast" | "ultra-fast") => {
                    Some("ultrafast")
                }
                [arg] if matches!(arg.as_str(), "off" | "flex" | "auto") => Some(arg.as_str()),
                _ => bail!("Usage: /fast [on|ultra|off|priority|flex|auto|status]"),
            };
            if let Some(tier) = action {
                provider.set_service_tier(tier)?;
            }
            json!({"service_tier": provider.service_tier(), "provider": provider.display_name()})
        }
        RuntimeCommand::Telemetry => {
            use crate::telemetry::TelemetryCategory;
            let usage = "Usage: /telemetry [all|none] or /telemetry <content|usage|crashes|features|cost|accounts> on|off";
            let parse_on = |v: &str| match v {
                "on" | "yes" | "true" | "1" => Some(true),
                "off" | "no" | "false" | "0" => Some(false),
                _ => None,
            };
            let mut checked = crate::telemetry::category_settings();
            let changed = match args {
                [] => false,
                [arg] if matches!(arg.as_str(), "show" | "status") => false,
                [arg] if matches!(arg.as_str(), "everything" | "all" | "on") => {
                    checked = [true; 6];
                    true
                }
                [arg] if matches!(arg.as_str(), "nothing" | "none" | "off") => {
                    checked = [false; 6];
                    true
                }
                [key, value] => {
                    let (Some(category), Some(on)) =
                        (TelemetryCategory::from_key(key), parse_on(value))
                    else {
                        bail!("{usage}");
                    };
                    if let Some(i) = TelemetryCategory::ALL.iter().position(|c| *c == category) {
                        checked[i] = on;
                    }
                    true
                }
                _ => bail!("{usage}"),
            };
            if changed {
                if checked.iter().any(|on| *on) && crate::telemetry::opt_out_forced_by_env() {
                    bail!("Telemetry is forced off by the runtime environment");
                }
                crate::telemetry::set_category_settings(checked);
            }
            let status = crate::telemetry::status();
            let categories: serde_json::Map<String, serde_json::Value> = TelemetryCategory::ALL
                .into_iter()
                .map(|c| (c.key().to_string(), json!(c.enabled())))
                .collect();
            json!({"enabled": status.enabled, "content_sharing_enabled": status.content_sharing_enabled, "categories": categories, "opt_out_source": status.opt_out_source.map(|source| source.as_str())})
        }
        RuntimeCommand::Subscription => {
            status_only(args)?;
            let configured = crate::subscription_catalog::has_credentials();
            if configured {
                let me = crate::subscription_api::fetch_subscription_me().await?;
                json!({"configured": true, "source": "live", "account": me})
            } else {
                json!({"configured": false, "source": "local", "cached_tier": crate::subscription_catalog::cached_tier().map(|tier| tier.as_str()), "message": "Log in to Jcode to fetch live hosted usage and spending limit."})
            }
        }
        RuntimeCommand::Usage => {
            return usage(args).await;
        }
        RuntimeCommand::Overnight
        | RuntimeCommand::Productivity
        | RuntimeCommand::Initiatives
        | RuntimeCommand::Premium
        | RuntimeCommand::Remote
        | RuntimeCommand::Auth
        | RuntimeCommand::Logout => {
            return crate::server::runtime_special_commands::execute(agent, command, args).await;
        }
    };
    let message = serde_json::to_string_pretty(&data)?;
    Ok((data, message))
}

pub(in crate::server) async fn usage(args: &[String]) -> Result<(Value, String)> {
    status_only(args)?;
    let (anthropic, openai) = crate::server::account_usage::runtime_snapshot().await;
    let message = usage_report(&anthropic, &openai);
    Ok((json!({"anthropic": anthropic, "openai": openai}), message))
}
