// Purpose: Execute agent context, info, memory, allocator, catalog cache, usage, model switch and reload debug commands for one agent.
// Invariants: Reject unknown commands, and before signalling reload hold the build store lock, confirm the published build is still current and smoke-test it.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
use super::{Agent, Arc, Mutex, Result, ServerIdentity};
use crate::build;

pub(super) async fn execute(
    agent: Arc<Mutex<Agent>>,
    trimmed: &str,
    server_identity: Option<&ServerIdentity>,
) -> Result<String> {
    if trimmed == "agent:context:prepare" {
        let mut agent = agent.lock().await;
        return Ok(serde_json::to_string_pretty(
            &agent.prepare_debug_context().await,
        )?);
    }

    if trimmed == "agent:context" {
        let agent = agent.lock().await;
        return Ok(serde_json::to_string_pretty(&agent.debug_context().await)?);
    }

    if trimmed == "agent:info" {
        let agent = agent.lock().await;
        let info = agent.debug_info();
        return Ok(serde_json::to_string_pretty(&info).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "agent:memory" {
        let agent = agent.lock().await;
        let info = agent.debug_memory_profile();
        return Ok(serde_json::to_string_pretty(&info).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "allocator" || trimmed == "allocator:info" {
        let info = crate::process_memory::allocator_info();
        return Ok(serde_json::to_string_pretty(&info).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "allocator:purge" {
        let tuning = crate::process_memory::purge_allocator()?;
        let payload = serde_json::json!({
            "status": "ok",
            "action": "purge",
            "tuning": tuning,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if let Some(ms) = trimmed.strip_prefix("allocator:decay:") {
        let ms = ms.trim();
        if ms.is_empty() {
            return Err(anyhow::anyhow!(
                "allocator:decay:<ms> requires a decay value in milliseconds"
            ));
        }
        let decay_ms: isize = ms.parse().map_err(|_| {
            anyhow::anyhow!("allocator:decay:<ms> requires an integer millisecond value")
        })?;
        let tuning = crate::process_memory::set_allocator_decay_ms(decay_ms, decay_ms)?;
        let payload = serde_json::json!({
            "status": "ok",
            "action": "set_decay",
            "dirty_decay_ms": decay_ms,
            "muzzy_decay_ms": decay_ms,
            "tuning": tuning,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "allocator:profile:on" {
        crate::process_memory::set_allocator_profiling_active(true)?;
        let payload = serde_json::json!({
            "status": "ok",
            "profiling_active": true,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "allocator:profile:off" {
        crate::process_memory::set_allocator_profiling_active(false)?;
        let payload = serde_json::json!({
            "status": "ok",
            "profiling_active": false,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if let Some(prefix) = trimmed.strip_prefix("allocator:profile:prefix:") {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            return Err(anyhow::anyhow!(
                "allocator:profile:prefix: requires a prefix"
            ));
        }
        crate::process_memory::set_allocator_profile_prefix(prefix)?;
        let payload = serde_json::json!({
            "status": "ok",
            "prefix": prefix,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "allocator:profile:dump" {
        let path = crate::process_memory::dump_allocator_profile(None)?;
        let payload = serde_json::json!({
            "status": "ok",
            "path": path,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if let Some(path) = trimmed.strip_prefix("allocator:profile:dump ") {
        let path = path.trim();
        if path.is_empty() {
            return Err(anyhow::anyhow!("allocator:profile:dump requires a path"));
        }
        let output_path =
            crate::process_memory::dump_allocator_profile(Some(std::path::Path::new(path)))?;
        let payload = serde_json::json!({
            "status": "ok",
            "path": output_path,
            "allocator": crate::process_memory::allocator_info(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "last_response" {
        let agent = agent.lock().await;
        return Ok(agent
            .last_assistant_text()
            .unwrap_or_else(|| "last_response: none".to_string()));
    }

    if trimmed == "state" {
        let agent = agent.lock().await;
        let mut payload = serde_json::json!({
            "session_id": agent.session_id(),
            "messages": agent.message_count(),
            "is_canary": agent.is_canary(),
            "provider": agent.provider_name(),
            "model": agent.provider_model(),
            "upstream_provider": agent.last_upstream_provider(),
        });
        if let Some(identity) = server_identity {
            payload["server_name"] = serde_json::json!(identity.name);
            payload["server_icon"] = serde_json::json!(identity.icon);
            payload["server_version"] = serde_json::json!(identity.version);
        }
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "usage" {
        let agent = agent.lock().await;
        let usage = agent.last_usage();
        return Ok(serde_json::to_string_pretty(&usage).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "help" {
        return Ok(
            "debug commands: state, usage, history, tools, tools:full, mcp:servers, mcp:tools, mcp:connect:<server> <json>, mcp:disconnect:<server>, mcp:reload, mcp:call:<server>:<tool> <json>, last_response, message:<text>, message_async:<text>, swarm_message:<text>, swarm_message_async:<text>, tool:<name> <json>, queue_interrupt:<content>, queue_interrupt_urgent:<content>, agent:info, agent:context, agent:context:prepare, agent:memory, allocator, allocator:profile:on, allocator:profile:off, allocator:profile:prefix:<prefix>, allocator:profile:dump [path], jobs, job_status:<id>, job_wait:<id>, sessions, create_session, create_session:<path>, create_session:selfdev:<path>, set_model:<model>, set_provider:<name>, trigger_extraction, available_models, reload, help".to_string()
        );
    }

    if trimmed.starts_with("set_model:") {
        let model = trimmed.strip_prefix("set_model:").unwrap_or("").trim();
        if model.is_empty() {
            return Err(anyhow::anyhow!("set_model: requires a model name"));
        }
        let mut agent = agent.lock().await;
        agent.set_model(model)?;
        let payload = serde_json::json!({
            "model": agent.provider_model(),
            "provider": agent.provider_name(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed.starts_with("set_provider:") {
        let provider = trimmed
            .strip_prefix("set_provider:")
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let claude_usage = crate::usage::get_sync();
        let claude_usage_exhausted =
            claude_usage.five_hour >= 0.99 && claude_usage.seven_day >= 0.99;
        let default_model = match provider.as_str() {
            "claude" | "anthropic" => {
                if claude_usage_exhausted {
                    "claude-sonnet-4-6"
                } else {
                    jcode_provider_core::DEFAULT_CLAUDE_MODEL
                }
            }
            "openai" | "codex" => jcode_provider_core::DEFAULT_OPENAI_MODEL,
            "openrouter" => "anthropic/claude-sonnet-4",
            "cursor" => "gpt-5",
            "copilot" => "copilot:claude-sonnet-4",
            "gemini" => "gemini-2.5-pro",
            "antigravity" => "default",
            _ => {
                return Err(anyhow::anyhow!(
                    "Unknown provider '{}'. Use: claude, openai, openrouter, cursor, copilot, gemini, antigravity",
                    provider
                ));
            }
        };
        let mut agent = agent.lock().await;
        agent.set_model(default_model)?;
        crate::telemetry::record_provider_switch();
        let payload = serde_json::json!({
            "model": agent.provider_model(),
            "provider": agent.provider_name(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "trigger_extraction" {
        let agent = agent.lock().await;
        let count = agent.extract_session_memories().await;
        let payload = serde_json::json!({
            "extracted": count,
            "message_count": agent.message_count(),
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "catalog_cache:stats" {
        return Ok(super::super::available_models_cache::stats().to_string());
    }
    if trimmed == "catalog_cache:clear" {
        super::super::available_models_cache::invalidate();
        return Ok(super::super::available_models_cache::stats().to_string());
    }
    if trimmed == "catalog_cache:reannounce" {
        crate::bus::Bus::global().publish(crate::bus::BusEvent::ModelsUpdated);
        return Ok(super::super::available_models_cache::stats().to_string());
    }
    if trimmed == "catalog_cache:invalidate" {
        super::super::available_models_cache::invalidate();
        // Reannounce without provider refresh or network I/O, so equivalent
        // connected clients exercise the same catalog broadcast path.
        crate::bus::Bus::global().publish(crate::bus::BusEvent::ModelsUpdated);
        return Ok(super::super::available_models_cache::stats().to_string());
    }

    if trimmed == "available_models" {
        let agent = agent.lock().await;
        let models = agent.available_models_display();
        return Ok(serde_json::to_string_pretty(&models).unwrap_or_else(|_| "[]".to_string()));
    }

    if trimmed == "reload" {
        let repo_dir = crate::build::get_repo_dir()
            .ok_or_else(|| anyhow::anyhow!("Could not find jcode repository directory"))?;

        let target_binary = crate::build::find_dev_binary(&repo_dir)
            .unwrap_or_else(|| build::release_binary_path(&repo_dir));
        if !target_binary.exists() {
            return Err(anyhow::anyhow!(format!(
                "No binary found at {}. Run 'jcode self-dev --build' first, or build with 'scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode' and publish current.",
                target_binary.display()
            )));
        }

        let source = crate::build::current_source_state(&repo_dir)?;
        let published = crate::build::publish_local_current_build_for_source(&repo_dir, &source)?;
        let hash = published.version;
        let _store_lock = jcode_build_support::acquire_build_store_lock()?;
        anyhow::ensure!(
            build::read_current_version()?.as_deref() == Some(hash.as_str()),
            "The current build changed before debug reload"
        );
        crate::build::smoke_test_server_binary(&published.versioned_path)?;
        crate::build::update_shared_server_symlink(&hash)?;
        crate::build::update_canary_symlink(&hash)?;

        let mut manifest = crate::build::BuildManifest::load()?;
        manifest.canary = Some(hash.clone());
        manifest.canary_status = Some(crate::build::CanaryStatus::Testing);
        manifest.save()?;

        let jcode_dir = crate::storage::jcode_dir()?;
        let info_path = jcode_dir.join("reload-info");
        std::fs::write(&info_path, format!("reload:{}", hash))?;

        let _request_id = super::super::send_reload_signal(hash.clone(), None, false);

        return Ok(format!(
            "Reload signal sent for build {}. Server will restart.",
            hash
        ));
    }

    Err(anyhow::anyhow!("Unknown debug command '{}'", trimmed))
}
