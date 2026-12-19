// Purpose: Supply environment guards, provider fixtures and single-response HTTP servers for runtime tests.
// Invariants: Restore prior settings on drop and use the shared environment lock across test modules.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_auth_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_stream_options_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_shape_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/image_input.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_history.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/stream_recovery.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── external: bytes [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_auth_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_pricing_deadlock_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_stream_options_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_shape_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/image_input.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_history.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/stream_recovery.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
use super::*;
use bytes::Bytes;
use futures::StreamExt;
use jcode_provider_openrouter::stream::OpenRouterStream;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;
use tempfile::TempDir;

pub(crate) struct SharedEnvLock;

pub(crate) static ENV_LOCK: SharedEnvLock = SharedEnvLock;

impl SharedEnvLock {
    /// Acquire the process-global test env lock.
    ///
    /// This recovers from a poisoned mutex (`into_inner`) instead of
    /// propagating the `PoisonError`. The env guard only protects shared
    /// process env state, so a panic in one test must not cascade into a
    /// flood of unrelated `PoisonError` failures across every other test
    /// that takes this lock.
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'static, ()> {
        jcode_base::storage::lock_test_env()
    }
}

pub(crate) struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    pub(crate) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::set_var(key, value);
        Self { key, previous }
    }

    pub(crate) fn remove(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::remove_var(key);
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
    }
}

fn test_config_dir(temp: &TempDir) -> std::path::PathBuf {
    // These fixtures set JCODE_HOME, which takes precedence over platform
    // HOME/XDG/APPDATA locations in app_config_dir().
    temp.path().join("config")
}

fn write_test_api_key(temp: &TempDir, env_file: &str, env_key: &str, value: &str) {
    let config_dir = test_config_dir(temp).join("jcode");
    std::fs::create_dir_all(&config_dir).expect("create test config dir");
    std::fs::write(config_dir.join(env_file), format!("{env_key}={value}\n"))
        .expect("write test api key");
}

fn isolate_openrouter_autodetect_env() -> Vec<EnvVarGuard> {
    let mut guards = vec![
        EnvVarGuard::remove("JCODE_OPENROUTER_API_BASE"),
        EnvVarGuard::remove("JCODE_OPENROUTER_API_KEY_NAME"),
        EnvVarGuard::remove("JCODE_OPENROUTER_ENV_FILE"),
        EnvVarGuard::remove("JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER"),
        EnvVarGuard::remove("JCODE_OPENROUTER_MODEL"),
        EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE"),
        EnvVarGuard::remove("JCODE_OPENROUTER_ALLOW_NO_AUTH"),
        EnvVarGuard::remove("JCODE_OPENROUTER_TRANSPORT_STATE"),
        EnvVarGuard::remove("JCODE_OPENROUTER_PROVIDER_FEATURES"),
        EnvVarGuard::remove("JCODE_OPENROUTER_MODEL_CATALOG"),
        EnvVarGuard::remove("JCODE_OPENROUTER_AUTH_HEADER"),
        EnvVarGuard::remove("JCODE_OPENROUTER_AUTH_HEADER_NAME"),
        EnvVarGuard::remove("JCODE_OPENROUTER_STATIC_MODELS"),
        EnvVarGuard::remove("JCODE_ACTIVE_PROVIDER"),
        EnvVarGuard::remove("JCODE_RUNTIME_PROVIDER"),
        EnvVarGuard::remove("JCODE_NAMED_PROVIDER_PROFILE"),
        EnvVarGuard::remove("JCODE_PROVIDER_PROFILE_NAME"),
        EnvVarGuard::remove("JCODE_PROVIDER_PROFILE_ACTIVE"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_API_BASE"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_API_KEY_NAME"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_ENV_FILE"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_SETUP_URL"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_DEFAULT_MODEL"),
        EnvVarGuard::remove("JCODE_OPENAI_COMPAT_LOCAL_ENABLED"),
    ];
    guards.extend(
        jcode_base::provider_catalog::openai_compatible_profiles()
            .iter()
            .map(|profile| EnvVarGuard::remove(profile.api_key_env)),
    );
    guards
}

#[path = "openrouter_tests/catalog_shape_tests.rs"]
mod catalog_shape_tests;

/// Extract the JSON request body from a captured raw HTTP request.
fn parse_captured_request_body(request: &str) -> serde_json::Value {
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or(request);
    serde_json::from_str(body)
        .unwrap_or_else(|err| panic!("captured request body should be JSON ({err}): {body}"))
}

fn make_endpoint(name: &str, throughput: f64, uptime: f64, cache: bool, cost: f64) -> EndpointInfo {
    EndpointInfo {
        provider_name: name.to_string(),
        tag: None,
        pricing: ModelPricing {
            prompt: Some(format!("{:.10}", cost)),
            completion: None,
            input_cache_read: if cache {
                Some("0.00000007".to_string())
            } else {
                None
            },
            input_cache_write: None,
        },
        context_length: None,
        max_completion_tokens: None,
        quantization: None,
        uptime_last_30m: Some(uptime),
        latency_last_30m: None,
        throughput_last_30m: Some(serde_json::json!({"p50": throughput})),
        supports_implicit_caching: Some(cache),
        status: Some(0),
    }
}

fn make_provider() -> OpenRouterProvider {
    OpenRouterProvider {
        client: jcode_provider_core::shared_http_client(),
        model: Arc::new(RwLock::new(DEFAULT_MODEL.to_string())),
        reasoning_effort: Arc::new(RwLock::new(None)),
        api_base: DEFAULT_API_BASE.to_string(),
        auth: Arc::new(|| {
            Ok(ProviderAuth::AuthorizationBearer {
                token: "test".to_string(),
                label: DEFAULT_API_KEY_NAME.to_string(),
            })
        }),
        supports_provider_features: true,
        supports_model_catalog: true,
        profile_id: None,
        builtin_azure: false,
        reasoning_effort_support: None,
        disable_reasoning_heuristics: false,
        static_reasoning_config: HashMap::new(),
        max_tokens: None,
        extra_body: None,
        thinking_prefill_seed: None,
        thinking_prefill_name: None,
        thinking_prefill_non_kimi: false,
        static_models: Vec::new(),
        static_model_config: HashMap::new(),
        static_context_limits: HashMap::new(),
        static_image_input_support: HashMap::new(),
        send_openrouter_headers: true,
        conversation_id: new_conversation_id(),
        cache_session_id: Mutex::new(None),
        models_cache: Arc::new(RwLock::new(ModelsCache::default())),
        model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
        endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        provider_routing: Arc::new(RwLock::new(ProviderRouting::default())),
        provider_pin: Arc::new(Mutex::new(None)),
        endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
    }
}

fn make_custom_compatible_provider() -> OpenRouterProvider {
    OpenRouterProvider {
        client: jcode_provider_core::shared_http_client(),
        model: Arc::new(RwLock::new(DEFAULT_MODEL.to_string())),
        reasoning_effort: Arc::new(RwLock::new(None)),
        api_base: "https://compat.example.test/v1".to_string(),
        auth: Arc::new(|| {
            Ok(ProviderAuth::AuthorizationBearer {
                token: "test".to_string(),
                label: "OPENAI_COMPAT_API_KEY".to_string(),
            })
        }),
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: None,
        builtin_azure: false,
        reasoning_effort_support: None,
        disable_reasoning_heuristics: false,
        static_reasoning_config: HashMap::new(),
        max_tokens: None,
        extra_body: None,
        thinking_prefill_seed: None,
        thinking_prefill_name: None,
        thinking_prefill_non_kimi: false,
        static_models: Vec::new(),
        static_model_config: HashMap::new(),
        static_context_limits: HashMap::new(),
        static_image_input_support: HashMap::new(),
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        cache_session_id: Mutex::new(None),
        models_cache: Arc::new(RwLock::new(ModelsCache::default())),
        model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
        endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        provider_routing: Arc::new(RwLock::new(ProviderRouting::default())),
        provider_pin: Arc::new(Mutex::new(None)),
        endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
    }
}

fn spawn_single_response_models_server(body: &'static str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake provider server");
    let addr = listener.local_addr().expect("fake provider addr");
    let (request_tx, request_rx) = mpsc::channel();

    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept fake provider request");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read timeout");
        let mut request = vec![0u8; 8192];
        let n = stream.read(&mut request).unwrap_or(0);
        let request = String::from_utf8_lossy(&request[..n]).into_owned();
        let _ = request_tx.send(request);

        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .expect("write fake provider response");
    });

    (format!("http://{addr}/v1"), request_rx)
}

pub(super) fn spawn_single_response_chat_server() -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake provider server");
    let addr = listener.local_addr().expect("fake provider addr");
    let (request_tx, request_rx) = mpsc::channel();

    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept fake provider request");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read timeout");
        let mut request = vec![0u8; 16384];
        let n = stream.read(&mut request).unwrap_or(0);
        let request = String::from_utf8_lossy(&request[..n]).into_owned();
        let _ = request_tx.send(request);

        let body = "data: [DONE]\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .expect("write fake provider response");
    });

    (format!("http://{addr}/v1"), request_rx)
}

#[path = "openrouter_wire_tests.rs"]
mod wire_tests;

#[path = "catalog_auth_tests.rs"]
mod catalog_auth;

#[path = "openrouter_tests_additional_tests.rs"]
mod additional_cache_breakpoint_preserves_shared_payload_when_already_marked;

#[path = "wire_cases_1_tests.rs"]
mod wire_cases_1;

#[path = "openrouter_tests/catalog_refresh.rs"]
mod catalog_refresh;
#[path = "openrouter_tests/context_limits.rs"]
mod context_limits;
#[path = "openrouter_tests/effort_requests.rs"]
mod effort_requests;
#[path = "openrouter_tests/effort_selection.rs"]
mod effort_selection;
#[path = "openrouter_tests/image_input.rs"]
mod image_input;
#[path = "openrouter_tests/model_switching.rs"]
mod model_switching;
#[path = "openrouter_tests/named_capabilities.rs"]
mod named_capabilities;
#[path = "openrouter_tests/profile_detection.rs"]
mod profile_detection;
#[path = "openrouter_tests/profile_options.rs"]
mod profile_options;
#[path = "openrouter_tests/provider_routing.rs"]
mod provider_routing;
#[path = "openrouter_tests/reasoning_history.rs"]
mod reasoning_history;
#[path = "openrouter_stream_options_tests.rs"]
mod stream_options;
#[path = "openrouter_tests/stream_recovery.rs"]
mod stream_recovery;
