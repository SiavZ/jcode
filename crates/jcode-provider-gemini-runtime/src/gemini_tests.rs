// Purpose: Check authentication precedence, project-sensitive session reuse, compaction and transient HTTP retry behavior.
// Invariants: Restore process overrides after each test, isolate token fixtures and never treat onboarding or daily quota errors as retryable.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini/src/onboarding.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// └── crates/jcode-provider-gemini-runtime/src/lib.rs
use super::*;

pub(super) struct EnvVarGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn invalidate(key: &str) {
        if matches!(key, "JCODE_GEMINI_FORCE_OAUTH" | "JCODE_HOME") {
            jcode_base::config::Config::invalidate_cache();
        }
    }

    pub(super) fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::set_var(key, value);
        Self::invalidate(key);
        Self { key, previous }
    }

    pub(super) fn set_value(key: &'static str, value: &str) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::set_var(key, value);
        Self::invalidate(key);
        Self { key, previous }
    }

    pub(super) fn unset(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::remove_var(key);
        Self::invalidate(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            jcode_base::env::set_var(self.key, previous);
        } else {
            jcode_base::env::remove_var(self.key);
        }
        Self::invalidate(self.key);
    }
}

#[test]
fn video_input_follows_the_selected_gemini_model_and_forks() {
    let _guard = jcode_base::storage::lock_test_env();
    let provider = GeminiProvider::new();
    provider.set_model("gemini:gemini-4-hydrogen").unwrap();
    assert!(provider.supports_video_input());
    let fork = provider.fork();
    for model in ["other-model", "gemini-3-pro-image", "gemini-3.8-flash-tts"] {
        provider.set_model(model).unwrap();
        assert!(!provider.supports_video_input(), "{model}");
    }
    assert!(fork.supports_video_input());
    let messages = [Message::user_with_images(
        "Watch this",
        vec![("video/mp4".into(), "AAAAAGZ0eXA=".into())],
    )];
    let result = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(provider.complete(&messages, &[], "", None));
    let Err(error) = result else {
        panic!("unsupported video reached Gemini dispatch");
    };
    assert!(error.to_string().contains("video"));
}

#[test]
fn auth_mode_prefers_api_key_when_present() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _google = EnvVarGuard::unset("GOOGLE_API_KEY");
    let _force = EnvVarGuard::unset("JCODE_GEMINI_FORCE_OAUTH");
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "test-developer-key");

    match GeminiProvider::auth_mode() {
        GeminiAuthMode::ApiKey(key) => assert_eq!(key, "test-developer-key"),
        GeminiAuthMode::Oauth => panic!("expected API-key auth mode when GEMINI_API_KEY is set"),
    }
}

#[test]
fn auth_mode_force_oauth_overrides_api_key() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _google = EnvVarGuard::unset("GOOGLE_API_KEY");
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "test-developer-key");
    let _force = EnvVarGuard::set_value("JCODE_GEMINI_FORCE_OAUTH", "1");

    assert!(matches!(GeminiProvider::auth_mode(), GeminiAuthMode::Oauth));
}

#[test]
fn auth_mode_defaults_to_oauth_without_api_key() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _key = EnvVarGuard::unset("GEMINI_API_KEY");
    let _google = EnvVarGuard::unset("GOOGLE_API_KEY");
    let _force = EnvVarGuard::unset("JCODE_GEMINI_FORCE_OAUTH");

    assert!(matches!(GeminiProvider::auth_mode(), GeminiAuthMode::Oauth));
}

#[test]
fn developer_api_base_url_defaults_to_generativelanguage() {
    let _guard = jcode_base::storage::lock_test_env();
    let _endpoint = EnvVarGuard::unset("GEMINI_API_ENDPOINT");
    let _version = EnvVarGuard::unset("GEMINI_API_VERSION");

    assert_eq!(
        GeminiProvider::developer_api_base_url(),
        "https://generativelanguage.googleapis.com/v1beta"
    );
}

#[test]
fn developer_api_base_url_honors_env_overrides() {
    let _guard = jcode_base::storage::lock_test_env();
    let _endpoint = EnvVarGuard::set_value("GEMINI_API_ENDPOINT", "https://example.test/");
    let _version = EnvVarGuard::set_value("GEMINI_API_VERSION", "/v9/");

    assert_eq!(
        GeminiProvider::developer_api_base_url(),
        "https://example.test/v9"
    );
}

#[test]
fn gemini_uses_jcode_compaction_so_long_sessions_have_a_safety_net() {
    // Regression guard: `supports_compaction()` gates the ENTIRE compaction
    // block in `Agent::messages_for_provider`, including the emergency
    // hard-compact and payload truncation at the 95% critical threshold.
    // Gemini has no native server-side compaction, so returning `false` here
    // left long sessions to grow until the provider rejected the prompt.
    let provider = GeminiProvider::new();
    assert!(
        provider.supports_compaction(),
        "Gemini must opt into jcode compaction; it has no native fallback"
    );
    assert!(
        provider.uses_jcode_compaction(),
        "uses_jcode_compaction() inherits supports_compaction(); both must be true \
         or the proactive/semantic modes and emergency recovery never run"
    );
}

#[test]
fn http_retry_policy_honors_server_delay_and_stops_at_the_attempt_limit() {
    use reqwest::StatusCode;
    assert_eq!(
        gemini_http_retry_delay(
            "generateContent",
            StatusCode::TOO_MANY_REQUESTS,
            "quota will reset after 0s",
            0,
            Some(Duration::from_secs(60)),
        ),
        Some(Duration::from_secs(60))
    );
    assert!(
        gemini_http_retry_delay(
            "generateContent",
            StatusCode::SERVICE_UNAVAILABLE,
            "No capacity available",
            MAX_HTTP_RETRIES,
            None,
        )
        .is_none()
    );
    for code in [400, 401, 403, 404, 501, 505] {
        assert!(
            gemini_http_retry_delay(
                "generateContent",
                StatusCode::from_u16(code).unwrap(),
                "",
                0,
                None,
            )
            .is_none()
        );
    }
    for code in [429, 500, 502, 503, 504] {
        assert!(
            gemini_http_retry_delay(
                "generateContent",
                StatusCode::from_u16(code).unwrap(),
                "temporary failure",
                0,
                None,
            )
            .is_some()
        );
    }
}

#[test]
fn http_retry_policy_does_not_replay_onboarding_or_persistent_quota_errors() {
    use reqwest::StatusCode;
    for body in [
        "daily quota exceeded",
        "tool outcome unknown: rate limit",
        "GenerateRequestsPerDay",
        "billing disabled",
        "INSUFFICIENT_QUOTA",
        "QUOTA_EXHAUSTED",
    ] {
        assert!(
            gemini_http_retry_delay(
                "generateContent",
                StatusCode::TOO_MANY_REQUESTS,
                body,
                0,
                Some(Duration::ZERO),
            )
            .is_none(),
            "must not retry {body}"
        );
    }
    assert!(
        gemini_http_retry_delay(
            "onboardUser",
            StatusCode::SERVICE_UNAVAILABLE,
            "backend unavailable",
            0,
            None,
        )
        .is_none()
    );
}

#[test]
fn runtime_state_key_changes_when_configured_project_or_auth_route_changes() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _project = EnvVarGuard::unset("GOOGLE_CLOUD_PROJECT");
    let _alias = EnvVarGuard::unset("GOOGLE_CLOUD_PROJECT_ID");
    let _force = EnvVarGuard::unset("JCODE_GEMINI_FORCE_OAUTH");
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "test-developer-key");
    let mut cfg = jcode_base::config::Config::default();
    cfg.provider.gemini_force_oauth = true;
    cfg.provider.gemini_project = Some("project-a".into());
    cfg.save().unwrap();
    let before = GeminiProvider::state_key();
    assert!(!before.api_key);
    assert_eq!(before.project.as_deref(), Some("project-a"));
    cfg.provider.gemini_project = Some("project-b".into());
    cfg.save().unwrap();
    assert_ne!(before, GeminiProvider::state_key());
    cfg.provider.gemini_force_oauth = false;
    cfg.save().unwrap();
    let after = GeminiProvider::state_key();
    assert!(after.api_key);
    assert_eq!(after.project, None);
}

#[test]
fn post_json_retries_transient_http_responses_against_local_server() {
    use std::io::{BufRead, Read, Write};
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let _endpoint = EnvVarGuard::set_value("CODE_ASSIST_ENDPOINT", &endpoint);
    gemini_auth::save_tokens(&gemini_auth::GeminiTokens {
        access_token: "synthetic-local-test-token".into(),
        refresh_token: "synthetic-local-test-refresh".into(),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: None,
    })
    .unwrap();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut requests = 0;
        for status in ["429 Too Many Requests", "503 Service Unavailable", "200 OK"] {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "local request timed out"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("accept: {err}"),
                }
            };
            // macOS accepts sockets with the listener's nonblocking mode.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&stream);
            let mut content_length = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse::<usize>().unwrap();
                }
            }
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"probe": true})
            );
            requests += 1;
            let body = if requests == 3 {
                r#"{"ok":true}"#
            } else {
                r#"{"error":{"message":"temporary failure"}}"#
            };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        requests
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut provider = GeminiProvider::new();
        provider.client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let response: Value = provider
            .post_json(
                &GeminiProvider::base_url(),
                "generateContent",
                &json!({"probe": true}),
            )
            .await
            .unwrap();
        assert_eq!(response, json!({"ok": true}));
    });
    assert_eq!(server.join().unwrap(), 3);
}

#[test]
fn ensure_state_replaces_oauth_cache_when_switching_to_api_key() {
    let _lock = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "test-developer-key");
    let _force = EnvVarGuard::set_value("JCODE_GEMINI_FORCE_OAUTH", "false");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let provider = GeminiProvider::new();
        *provider.state.lock().await = Some(CachedGeminiState {
            key: GeminiStateKey {
                api_key: false,
                project: Some("old-project".into()),
            },
            state: GeminiRuntimeState {
                project_id: "old-project".into(),
                session_id: "old-session".into(),
            },
        });
        let state = provider.ensure_state().await.unwrap();
        assert!(state.project_id.is_empty());
        assert_ne!(state.session_id, "old-session");
        assert_eq!(
            provider.ensure_state().await.unwrap().session_id,
            state.session_id
        );
    });
}

#[test]
fn http_retry_policy_retries_interactions_high_demand_503() {
    let body = "gemini-4-hydrogen is currently experiencing high demand, spikes in demand are usually temporary.";
    assert!(
        gemini_http_retry_delay(
            "interactions",
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            body,
            0,
            None,
        )
        .is_some()
    );
}
