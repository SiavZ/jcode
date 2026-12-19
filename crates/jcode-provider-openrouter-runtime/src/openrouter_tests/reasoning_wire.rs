// Purpose: Capture named reasoning overrides and swarm effort translation across request formats.
// Invariants: Respect model effort ladders and isolate the process-global configuration case in its own child.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn named_profile_reasoning_defaults_and_swarm_respect_model_effort_ladder_on_wire() {
    let _lock = ENV_LOCK.lock();
    let namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let global_effort = EnvVarGuard::set("JCODE_OPENAI_REASONING_EFFORT", "low");
    let swarm_effort = EnvVarGuard::set("JCODE_SWARM_ROOT_EFFORT", "low");
    for (efforts, default, selected, expected) in [
        (&["high"][..], None, None, None),
        (&["high"][..], Some("low"), None, None),
        (&["high"][..], Some("none"), None, None),
        (&["high"][..], Some("high"), None, Some("high")),
        (&["low", "high"][..], None, None, Some("low")),
        (&["high"][..], None, Some("swarm"), None),
        (&["low", "high"][..], None, Some("swarm"), Some("low")),
    ] {
        jcode_base::config::invalidate_config_cache();
        let (api_base, captured) = spawn_single_response_chat_server();
        let profile = jcode_base::config::NamedProviderConfig {
            base_url: api_base,
            auth: jcode_base::config::NamedProviderAuth::None,
            default_model: Some("future-reasoner".into()),
            disable_reasoning_heuristics: true,
            models: vec![jcode_base::config::NamedProviderModelConfig {
                id: "future-reasoner".into(),
                reasoning: Some(true),
                reasoning_efforts: efforts.iter().map(|effort| (*effort).into()).collect(),
                reasoning_effort: default.map(str::to_string),
                ..Default::default()
            }],
            ..Default::default()
        };
        let provider = OpenRouterProvider::new_named_openai_compatible("custom", &profile).unwrap();
        assert!(provider.set_reasoning_effort("none").is_err());
        if let Some(selected) = selected {
            provider.set_reasoning_effort(selected).unwrap();
        } else {
            assert_eq!(provider.reasoning_effort().as_deref(), expected);
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut stream = provider
                .complete(&[Message::user("hello")], &[], "test", None)
                .await
                .unwrap();
            while let Some(event) = stream.next().await {
                event.unwrap();
            }
        });
        let raw = captured.recv_timeout(Duration::from_secs(5)).unwrap();
        let body: serde_json::Value =
            serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body.get("reasoning_effort")
                .and_then(|value| value.as_str()),
            expected,
            "efforts={efforts:?} default={default:?} selected={selected:?}: {body}"
        );
    }
    drop((namespace, global_effort, swarm_effort));
    jcode_base::config::invalidate_config_cache();
}

#[test]
fn issue_2020_explicit_none_respects_compatible_profile_opt_in_on_wire() {
    let _lock = ENV_LOCK.lock();
    for (profile_id, model, support, reasoning, efforts, expected) in [
        (
            "litellm",
            "deepseek-reasoner",
            Some(true),
            true,
            &[][..],
            Some("none"),
        ),
        ("litellm", "gpt-5", Some(true), true, &[][..], Some("none")),
        (
            "litellm",
            "deepseek-reasoner",
            Some(false),
            true,
            &[][..],
            None,
        ),
        (
            "litellm",
            "deepseek-reasoner",
            Some(true),
            false,
            &[][..],
            None,
        ),
        ("deepseek", "deepseek-reasoner", None, true, &[][..], None),
        ("zai", "glm-5", None, true, &[][..], None),
        ("custom", "gpt-5", None, true, &[][..], None),
        (
            "a6api",
            "gpt-6-luna",
            None,
            true,
            &["none", "low"][..],
            Some("none"),
        ),
        (
            "a6api",
            "deepseek-future",
            None,
            true,
            &["none", "high"][..],
            Some("none"),
        ),
        (
            "a6api",
            "gpt-6.2-sol",
            None,
            true,
            &["low", "high"][..],
            None,
        ),
    ] {
        let (api_base, captured) = spawn_single_response_chat_server();
        let profile = jcode_base::config::NamedProviderConfig {
            base_url: api_base,
            api_key: Some("test-key".into()),
            default_model: Some(model.into()),
            supports_reasoning_effort: support,
            models: vec![jcode_base::config::NamedProviderModelConfig {
                id: model.into(),
                reasoning: Some(reasoning),
                reasoning_efforts: efforts.iter().map(|effort| (*effort).into()).collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let provider =
            OpenRouterProvider::new_named_openai_compatible(profile_id, &profile).unwrap();
        if expected.is_some() {
            provider.set_reasoning_effort("none").unwrap();
        } else {
            // Unsupported routes must not leak even a previously stored effort.
            *provider.reasoning_effort.try_write().unwrap() = Some("none".into());
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut stream = provider
                .complete(&[Message::user("hello")], &[], "test", None)
                .await
                .unwrap();
            while let Some(event) = stream.next().await {
                event.unwrap();
            }
        });
        let raw = captured.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(raw.starts_with("POST /v1/chat/completions "), "{raw}");
        let body: serde_json::Value =
            serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], model);
        assert_eq!(
            body.get("reasoning_effort").and_then(|v| v.as_str()),
            expected,
            "profile={profile_id} model={model} support={support:?} reasoning={reasoning}: {body}"
        );
        assert!(body.get("reasoning").is_none(), "{body}");
    }
}

#[test]
fn configured_swarm_root_effort_covers_all_wire_formats() {
    let unified = make_provider();
    let deepseek = OpenRouterProvider {
        profile_id: Some("deepseek".into()),
        ..make_custom_compatible_provider()
    };
    let openai = OpenRouterProvider {
        profile_id: Some("zai".into()),
        ..make_custom_compatible_provider()
    };
    let vsllm = OpenRouterProvider {
        profile_id: Some("vsllm".into()),
        ..make_custom_compatible_provider()
    };
    for mode in ["swarm"] {
        for (provider, strict, field, max) in [
            (&unified, false, "reasoning", "xhigh"),
            (&deepseek, false, "reasoning_effort", "max"),
            (&openai, false, "reasoning_effort", "max"),
            (&openai, true, "reasoning_effort", "xhigh"),
            (&vsllm, false, "reasoning_effort", "max"),
            (&vsllm, true, "reasoning_effort", "xhigh"),
        ] {
            provider.set_reasoning_effort(mode).unwrap();
            for (resolved, expected) in [("low", "low"), ("medium", "medium"), ("max", max)] {
                let mut request = serde_json::json!({});
                assert!(provider.apply_resolved_reasoning_effort(&mut request, resolved, strict));
                let wire = if field == "reasoning" {
                    &request[field]["effort"]
                } else {
                    &request[field]
                };
                assert_eq!(wire, expected);
                assert_eq!(provider.reasoning_effort().as_deref(), Some(mode));
            }
            let mut request = serde_json::json!({});
            assert_eq!(
                provider.apply_resolved_reasoning_effort(&mut request, "none", strict),
                field == "reasoning"
            );
            if field == "reasoning" {
                assert_eq!(request[field]["effort"], "none");
            } else {
                assert!(request.get(field).is_none());
            }
        }
    }
    for (effort, expected) in [("minimal", "low"), ("xhigh", "high")] {
        let mut request = serde_json::json!({});
        assert!(deepseek.apply_resolved_reasoning_effort(&mut request, effort, false));
        assert_eq!(request["reasoning_effort"], expected);
    }
}

#[test]
fn configured_swarm_root_effort_reads_real_config() {
    // Run this single test in a child process so changing config cannot race
    // other provider tests or reuse an already-initialized global config cache.
    if jcode_env::var_os("JCODE_TEST_SWARM_ROOT_CHILD").is_none() {
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env("JCODE_TEST_SWARM_ROOT_CHILD", "1")
            .env("JCODE_SWARM_ROOT_EFFORT", "low")
            .output()
            .expect("run isolated config test");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    {
        let (mode, expected) = ("swarm", "low");
        let (api_base, request_rx) = spawn_single_response_chat_server();
        let provider = OpenRouterProvider {
            api_base,
            supports_model_catalog: false,
            ..make_provider()
        };
        provider.set_reasoning_effort(mode).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut stream = provider.complete(&[], &[], "test", None).await.unwrap();
            while let Some(event) = stream.next().await {
                event.unwrap();
            }
        });
        let request = request_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            request.contains(&format!(r#""reasoning":{{"effort":"{expected}"}}"#)),
            "{request}"
        );
        assert_eq!(provider.reasoning_effort().as_deref(), Some(mode));
    }
}
