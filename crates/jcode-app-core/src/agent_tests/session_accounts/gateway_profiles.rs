// Purpose: Run sessions on two gateway profiles while the login behind one of them is rejected.
// Invariants: The rejection keeps only that profile from being asked again. No request leaves the process.
use super::*;
use crate::provider::external::{OpenRouterRuntimeSpec, register_openrouter_factory};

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
