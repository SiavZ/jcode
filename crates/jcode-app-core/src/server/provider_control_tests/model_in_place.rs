// Purpose: Change the model on every path the server has and check whether the provider session survives.
// Invariants: It survives only while the same Claude Code account serves the session. Every other provider starts over.
use super::*;
use crate::auth::lifecycle::AuthActivationResult;
use crate::provider::{AccountProviderKind, RouteSelection};

const OLD: &str = "claude-opus-5-5";
const NEW: &str = "claude-sonnet-5-5";

/// `next` is the account that serves the session after the change.
struct Switching {
    name: &'static str,
    next: &'static str,
    model: StdMutex<String>,
    account: StdMutex<&'static str>,
}

#[async_trait]
impl Provider for Switching {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        anyhow::bail!("no turn runs here")
    }
    fn name(&self) -> &str {
        self.name
    }
    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }
    fn set_model(&self, spec: &str) -> anyhow::Result<()> {
        let model = spec.rsplit(':').next().unwrap().to_string();
        if model == NEW {
            *self.account.lock().unwrap() = self.next;
        }
        *self.model.lock().unwrap() = model;
        Ok(())
    }
    fn available_models_for_switching(&self) -> Vec<String> {
        vec![OLD.into(), NEW.into()]
    }
    fn resolved_account_label(&self, _: AccountProviderKind) -> Option<String> {
        Some(self.account.lock().unwrap().to_string())
    }
    fn fork(&self) -> Arc<dyn Provider> {
        unreachable!("not forked")
    }
}

fn route() -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: NEW.into(),
        provider: "Claude Code".into(),
        api_method: "claude-code".into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

/// The provider session left after `path` changed the model.
async fn session_after(
    path: &str,
    name: &'static str,
    next: &'static str,
) -> (String, Option<String>) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let id = "session_model_in_place";
    let mut saved = crate::session::Session::create_with_id(id.into(), None, None);
    saved.model = Some(OLD.into());
    saved.provider_session_id = Some("native-session".into());
    saved.save_prepared().unwrap();
    let provider = Switching {
        name,
        next,
        model: StdMutex::new(OLD.into()),
        account: StdMutex::new("first"),
    };
    let mut agent = Agent::new(Arc::new(provider), Registry::empty());
    agent.restore_session(id).unwrap();
    let kept = |agent: &Agent| agent.session_for_history().provider_session_id.clone();
    assert_eq!(kept(&agent).as_deref(), Some("native-session"));
    let agent = Arc::new(Mutex::new(agent));
    let (tx, _rx) = mpsc::unbounded_channel();
    match path {
        "set_model" => handle_set_model(1, NEW.into(), &agent, &tx).await,
        "cycle_model" => handle_cycle_model(1, 1, &agent, &tx).await,
        "set_route" => {
            let selection = RouteSelection::from_model_route(&route());
            handle_set_route(1, selection, false, &agent, &tx).await
        }
        "auth_model" => {
            let login = AuthActivationResult::default();
            apply_auth_runtime_model_to_agent(&login, Some(NEW), &agent, None).await
        }
        "auth_route" => apply_auth_route_to_agent(&route(), &agent, None).await,
        _ => unreachable!("{path}"),
    }
    let agent = agent.lock().await;
    (agent.provider_model(), kept(&agent))
}

#[tokio::test]
async fn a_model_change_keeps_the_session_of_the_same_claude_code_account_only() {
    let mut wrong = Vec::new();
    for path in [
        "set_model",
        "cycle_model",
        "set_route",
        "auth_model",
        "auth_route",
    ] {
        for (name, next, expected) in [
            ("Claude Code", "first", Some("native-session")),
            ("Claude Code", "second", None),
            ("mock-auth", "first", None),
        ] {
            let (model, kept) = session_after(path, name, next).await;
            assert_eq!(model, NEW, "{path} on {name}");
            if kept.as_deref() != expected {
                wrong.push(format!("{path} on {name}, then account {next}: {kept:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
