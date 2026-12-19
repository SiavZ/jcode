// Purpose: Describe saved, source and applied model and credential choices so attached startup can compare a session with its provider and agent.
// Invariants: Derive stable routes only for known account provider kinds and compare choices by model, route and credential mode.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup/identity.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// └── crates/jcode-provider-core/src/lib.rs
use super::{Agent, CredentialMode, Pins};
use crate::provider::Provider;
use jcode_provider_core::AccountProviderKind;

#[derive(Clone, PartialEq)]
pub(super) struct SavedChoice {
    pub(super) model: Option<String>,
    provider: Option<String>,
    route: Option<String>,
    pins: Pins,
    failover: Option<bool>,
}
impl SavedChoice {
    pub(super) fn stable_route(route: Option<&str>, pins: &Pins) -> Option<String> {
        route.map(|route| {
            let Some((method, _)) = route.split_once('@') else {
                return route.to_owned();
            };
            let family = match method {
                "claude-oauth" => Some(AccountProviderKind::Claude),
                "openai-oauth" => Some(AccountProviderKind::OpenAi),
                "claude-code" | "claude_code" => Some(AccountProviderKind::ClaudeCode),
                _ => None,
            };
            if family.is_some_and(|kind| {
                pins.get(kind.key())
                    .is_some_and(|pin| pin.record_id.is_some())
            }) {
                method.to_owned()
            } else {
                route.to_owned()
            }
        })
    }
    pub(super) fn of(session: &crate::session::Session) -> Self {
        let mut pins = session.account_pins.clone();
        for pin in pins.values_mut() {
            if pin.record_id.is_some() {
                pin.label.clear();
                pin.identity = None;
            }
        }
        Self {
            model: session.model.clone(),
            provider: session.provider_key.clone(),
            route: Self::stable_route(session.route_api_method.as_deref(), &pins),
            pins,
            failover: session.account_failover,
        }
    }
}
pub(super) enum Origin {
    Live(String, u64),
    Dormant(SavedChoice),
    New,
}
#[derive(Clone, PartialEq)]
pub(super) struct SourceChoice {
    model: String,
    provider: String,
    mode: CredentialMode,
    explicit_provider: Option<String>,
    pub(super) activate_claude: bool,
}
impl SourceChoice {
    pub(super) fn of(provider: &dyn Provider) -> Self {
        let pins = AccountProviderKind::ALL
            .into_iter()
            .filter_map(|kind| {
                provider
                    .account_pin(kind)
                    .map(|pin| (kind.key().to_owned(), pin))
            })
            .collect();
        Self {
            model: provider.model(),
            provider: provider.name().into(),
            mode: provider.credential_mode(),
            explicit_provider: SavedChoice::stable_route(
                provider
                    .explicit_provider_pin_for_current_model()
                    .as_deref(),
                &pins,
            ),
            activate_claude: matches!(
                provider.name().to_ascii_lowercase().as_str(),
                "claude" | "anthropic"
            ) && provider.credential_mode() != CredentialMode::ApiKey,
        }
    }
    pub(super) fn current_matches(&self, provider: &dyn Provider) -> bool {
        self == &Self::of(provider)
    }
}
pub(super) struct Applied {
    generation: String,
    revision: u64,
    source: SourceChoice,
    saved: SavedChoice,
}
impl Applied {
    pub(super) fn of(agent: &Agent) -> Self {
        let observer = agent.server_turn_observer();
        Self {
            generation: observer.runtime_generation().into(),
            revision: observer.user_choice_revision(),
            source: SourceChoice::of(agent.provider_handle().as_ref()),
            saved: SavedChoice::of(agent.session_for_split()),
        }
    }
    pub(super) fn matches(&self, agent: &Agent) -> bool {
        let observer = agent.server_turn_observer();
        self.generation == observer.runtime_generation()
            && self.revision == observer.user_choice_revision()
            && self
                .source
                .current_matches(agent.provider_handle().as_ref())
            && self.saved == SavedChoice::of(agent.session_for_split())
    }
}
