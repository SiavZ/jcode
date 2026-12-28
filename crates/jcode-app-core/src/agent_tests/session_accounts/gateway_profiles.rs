// Purpose: Run sessions on two gateway profiles while the login behind one of them is rejected.
// Invariants: The rejection keeps only that profile from being asked again. No request leaves this machine.
use super::*;
use crate::provider::external::{
    ANTHROPIC_RUNTIME, OpenRouterRuntimeSpec, instantiate_external_provider,
    register_external_provider, register_external_provider_fallible, register_openrouter_factory,
};
use std::io::{BufRead, Read, Write};

const REJECTED: &str = "OpenAI-compatible chat request failed\n  status: 401 Unauthorized\n  \
    response: OAuth access token has been revoked.";

/// The runtime of one `[providers.<name>]` profile. `revoked` has no valid login.
struct Gateway {
    name: String,
    asked: Arc<StdMutex<Vec<String>>>,
}

#[async_trait]
impl Provider for Gateway {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        self.asked.lock().unwrap().push(self.name.clone());
        let events = if self.name == "revoked" {
            vec![Err(anyhow::anyhow!(REJECTED))]
        } else {
            vec![
                Ok(StreamEvent::TextDelta("ok".into())),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ]
        };
        Ok(Box::pin(tokio_stream::iter(events)))
    }
    fn name(&self) -> &str {
        "openrouter"
    }
    fn display_name(&self) -> String {
        self.name.clone()
    }
    fn set_model(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn direct_openai_compatible_route_parts(&self) -> Option<(String, String, String)> {
        let method = format!("openai-compatible:{}", self.name);
        Some((self.name.clone(), method, String::new()))
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            name: self.name.clone(),
            asked: self.asked.clone(),
        })
    }
}

#[tokio::test]
async fn a_rejected_login_of_one_gateway_profile_does_not_stop_another() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let profile = |name: &str| {
        format!(
            "[providers.{name}]\ntype = \"openai-compatible\"\nauth = \"none\"\n\
             base_url = \"http://127.0.0.1:9/v1\"\nmodel_catalog = false\n\
             [[providers.{name}.models]]\nid = \"opus\"\n"
        )
    };
    let config = std::path::PathBuf::from(jcode_env::var_os("JCODE_HOME").unwrap());
    std::fs::create_dir_all(&config).unwrap();
    let text = profile("revoked") + &profile("valid");
    std::fs::write(config.join("config.toml"), text).unwrap();
    crate::config::Config::invalidate_cache();
    let asked = Arc::new(StdMutex::new(Vec::new()));
    let log = asked.clone();
    register_openrouter_factory(move |spec| match spec {
        OpenRouterRuntimeSpec::NamedProfile { name, .. } => Ok(Arc::new(Gateway {
            name,
            asked: log.clone(),
        })),
        _ => anyhow::bail!("only named profiles here"),
    });

    let mut answers = Vec::new();
    for name in ["revoked", "valid", "revoked"] {
        let provider = crate::provider::MultiProvider::new_fast();
        provider.set_model(&format!("{name}:opus")).unwrap();
        let mut agent = Agent::new(Arc::new(provider), Registry::empty());
        let answer = agent.run_once_capture("hello").await;
        answers.push(answer.unwrap_or_else(|error| format!("{error:#}")));
    }
    register_openrouter_factory(|_| anyhow::bail!("no OpenRouter runtime in this test binary"));
    drop(sandbox);
    crate::config::Config::invalidate_cache();

    assert!(answers[0].starts_with(REJECTED), "{answers:#?}");
    assert_eq!(answers[1].trim(), "ok", "{answers:#?}");
    // The rejected profile itself is not asked again right away.
    assert!(answers[2].starts_with("No tokens/providers left"));
    assert!(answers[2].contains("401 Unauthorized"), "{answers:#?}");
    assert_eq!(*asked.lock().unwrap(), ["revoked", "valid"]);
}

/// A Claude Messages gateway. It rejects the login of every path with `revoked`
/// in it, and notes each path it was asked for.
fn messages_gateway(asked: Arc<StdMutex<Vec<String>>>) -> std::net::SocketAddr {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    std::thread::spawn(move || {
        for socket in server.incoming() {
            let mut socket = socket.unwrap();
            let mut reader = std::io::BufReader::new(socket.try_clone().unwrap());
            let (mut path, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().to_string();
                } else if let Some(value) =
                    line.to_ascii_lowercase().strip_prefix("content-length:")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let (status, kind, body) = if path.contains("revoked") {
                let error = r#"{"type":"error","error":{"type":"authentication_error","message":"revoked"}}"#;
                ("401 Unauthorized", "application/json", error.to_string())
            } else {
                let events = [
                    r#"{"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
                    r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                    r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}"#,
                    r#"{"type":"content_block_stop","index":0}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
                    r#"{"type":"message_stop"}"#,
                ];
                let events = events.map(|event| {
                    let kind = event.split('"').nth(3).unwrap();
                    format!("event: {kind}\ndata: {event}\n\n")
                });
                ("200 OK", "text/event-stream", events.concat())
            };
            asked.lock().unwrap().push(path);
            write!(
                socket,
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    address
}

/// The same for `anthropic-compatible` profiles. They run in the slot of the
/// Claude API, whose own login must not be held back either.
#[tokio::test]
async fn a_rejected_login_of_one_claude_gateway_profile_does_not_stop_another() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let asked = Arc::new(StdMutex::new(Vec::new()));
    let gateway = messages_gateway(asked.clone());
    let profile = |name: &str| {
        format!(
            "[providers.{name}]\ntype = \"anthropic-compatible\"\nauth = \"none\"\n\
             base_url = \"http://{gateway}/{name}\"\ndefault_model = \"claude-opus-5-5\"\n\
             [[providers.{name}.models]]\nid = \"claude-opus-5-5\"\n"
        )
    };
    let config = std::path::PathBuf::from(jcode_env::var_os("JCODE_HOME").unwrap());
    std::fs::create_dir_all(&config).unwrap();
    let text = profile("claude-revoked") + &profile("claude-valid");
    std::fs::write(config.join("config.toml"), text).unwrap();
    crate::config::Config::invalidate_cache();
    let previous = instantiate_external_provider(ANTHROPIC_RUNTIME);
    register_external_provider(ANTHROPIC_RUNTIME, || {
        Arc::new(jcode_provider_anthropic_runtime::AnthropicProvider::new())
    });

    let mut answers = Vec::new();
    for name in ["claude-revoked", "claude-valid", "claude-revoked"] {
        let provider = crate::provider::MultiProvider::new_fast();
        provider
            .set_model(&format!("{name}:claude-opus-5-5"))
            .unwrap();
        let mut agent = Agent::new(Arc::new(provider), Registry::empty());
        let answer = agent.run_once_capture("hello").await;
        answers.push(answer.unwrap_or_else(|error| format!("{error:#}")));
    }
    let own_login = crate::provider::provider_unavailability_detail_for_account("anthropic-api");
    crate::provider::clear_provider_unavailable_for_account("anthropic-api");
    register_external_provider_fallible(ANTHROPIC_RUNTIME, move || previous.clone());
    drop(sandbox);
    crate::config::Config::invalidate_cache();

    assert!(answers[0].contains("401 Unauthorized"), "{answers:#?}");
    assert_eq!(answers[1].trim(), "ok", "{answers:#?}");
    // The rejected profile itself is not asked again right away.
    assert!(answers[2].starts_with("No tokens/providers left"));
    assert!(answers[2].contains("401 Unauthorized"), "{answers:#?}");
    let asked = asked.lock().unwrap();
    let asked: Vec<_> = asked
        .iter()
        .filter_map(|path| path.split('/').nth(1))
        .collect();
    assert_eq!(asked, ["claude-revoked", "claude-valid"]);
    assert_eq!(own_login, None);
}
