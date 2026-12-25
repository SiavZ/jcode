// Purpose: Simulate per-account stream errors and record each session's requests for the rotation tests.
// Invariants: Reset process-wide denial state around fixtures and keep each fake runtime's pin independent.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover_api_pin.rs
// ├── crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/exhaustion_file.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/quota_recheck.rs
// ├── crates/jcode-base/src/provider/tests/quota_snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover_api_pin.rs
// ├── crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/quota_recheck.rs
// └── crates/jcode-base/src/provider/tests/quota_snapshot.rs
// Per-session same-provider account failover (slice S3).
//
// Fake Claude/OpenAI runtimes implement the account-pin trait methods
// themselves (so these tests do not depend on the real S2 plumbing) and
// resolve the account per request: the pin, else the stored default account.
// A shared `FakeAccountWorld` decides how each account answers and records
// which account served every request.

use jcode_provider_core::{AccountPin, AccountProviderKind};

#[path = "quota_recheck.rs"]
mod quota_recheck;

#[derive(Clone, Debug)]
enum FakeAccountBehavior {
    /// Streams "hi from <label>".
    Ok,
    /// HTTP 200 stream whose first item is a marked usage-limit 429.
    InStreamUsageLimit { resets_at: i64 },
    /// A marked usage-limit 429 with no reset time (no reset headers).
    InStreamUsageLimitNoReset,
    /// Same, delivered as a `StreamEvent::Error` (OpenAI WebSocket shape).
    InStreamUsageLimitEvent { resets_at: i64 },
    /// An ordinary short 429 inside the stream (no usage-limit marker).
    InStreamShort429,
    /// A synchronous error before any stream exists.
    SyncError(&'static str),
}

#[derive(Default)]
struct FakeAccountWorld {
    behavior: std::sync::Mutex<std::collections::HashMap<String, FakeAccountBehavior>>,
    /// (session tag, label) per request, in order.
    requests: std::sync::Mutex<Vec<(&'static str, String)>>,
}

impl FakeAccountWorld {
    fn set(&self, label: &str, behavior: FakeAccountBehavior) {
        self.behavior
            .lock()
            .unwrap()
            .insert(label.to_string(), behavior);
    }

    fn behavior(&self, label: &str) -> FakeAccountBehavior {
        self.behavior
            .lock()
            .unwrap()
            .get(label)
            .cloned()
            .unwrap_or(FakeAccountBehavior::Ok)
    }

    fn requests(&self) -> Vec<(&'static str, String)> {
        self.requests.lock().unwrap().clone()
    }

    fn labels_for(&self, session: &str) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|(tag, _)| *tag == session)
            .map(|(_, label)| label)
            .collect()
    }
}

struct FakeAccountRuntime {
    kind: AccountProviderKind,
    session: &'static str,
    world: Arc<FakeAccountWorld>,
    pin: std::sync::RwLock<Option<AccountPin>>,
    model: std::sync::RwLock<String>,
}

impl FakeAccountRuntime {
    fn new(
        kind: AccountProviderKind,
        session: &'static str,
        world: Arc<FakeAccountWorld>,
    ) -> Arc<Self> {
        let model = match kind {
            AccountProviderKind::Claude => "claude-opus-4-6",
            AccountProviderKind::OpenAi => "gpt-5.4",
            AccountProviderKind::ClaudeCode => "claude-opus-4-6",
        };
        Arc::new(Self {
            kind,
            session,
            world,
            pin: std::sync::RwLock::new(None),
            model: std::sync::RwLock::new(model.to_string()),
        })
    }

    /// Pin, else the stored default account (like the real scoped load).
    fn current_label(&self) -> String {
        if let Some(pin) = self.pin.read().unwrap().as_ref() {
            return pin.label.clone();
        }
        match self.kind {
            AccountProviderKind::Claude => crate::auth::claude::active_account_label(),
            AccountProviderKind::OpenAi => crate::auth::codex::active_account_label(),
            AccountProviderKind::ClaudeCode => None,
        }
        .unwrap_or_else(|| "default".to_string())
    }
}

#[async_trait::async_trait]
impl Provider for FakeAccountRuntime {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        use crate::message::{ConnectionPhase, StreamEvent};
        let label = self.current_label();
        self.world
            .requests
            .lock()
            .unwrap()
            .push((self.session, label.clone()));
        let connecting: anyhow::Result<StreamEvent> = Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::Connecting,
        });
        let items: Vec<anyhow::Result<StreamEvent>> = match self.world.behavior(&label) {
            FakeAccountBehavior::SyncError(message) => anyhow::bail!("{message}"),
            FakeAccountBehavior::Ok => vec![
                connecting,
                Ok(StreamEvent::TextDelta(format!("hi from {label}"))),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ],
            FakeAccountBehavior::InStreamUsageLimit { resets_at } => vec![
                connecting,
                Err(anyhow::anyhow!(
                    "Anthropic API error (429 Too Many Requests): rate_limit_error Usage limit reached for this Claude account. {}",
                    jcode_provider_core::account_usage_limit_marker(Some(resets_at))
                )),
            ],
            FakeAccountBehavior::InStreamUsageLimitNoReset => vec![
                connecting,
                Err(anyhow::anyhow!(
                    "Anthropic API error (429 Too Many Requests): rate_limit_error Usage limit reached for this Claude account. {}",
                    jcode_provider_core::account_usage_limit_marker(None)
                )),
            ],
            FakeAccountBehavior::InStreamUsageLimitEvent { resets_at } => vec![
                connecting,
                Ok(StreamEvent::Error {
                    message: format!(
                        "usage_limit_reached: The usage limit has been reached {}",
                        jcode_provider_core::account_usage_limit_marker(Some(resets_at))
                    ),
                    retry_after_secs: None,
                }),
            ],
            FakeAccountBehavior::InStreamShort429 => vec![
                connecting,
                Err(anyhow::anyhow!(
                    "Anthropic API error (429 Too Many Requests): rate_limit_error"
                )),
            ],
        };
        Ok(Box::pin(futures::stream::iter(items)))
    }

    fn name(&self) -> &'static str {
        match self.kind {
            AccountProviderKind::Claude => "anthropic",
            AccountProviderKind::OpenAi => "openai",
            AccountProviderKind::ClaudeCode => "claude-code",
        }
    }

    fn model(&self) -> String {
        self.model.read().unwrap().clone()
    }

    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        *self.model.write().unwrap() = model.to_string();
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        let fork = Self::new(self.kind, self.session, Arc::clone(&self.world));
        *fork.pin.write().unwrap() = self.pin.read().unwrap().clone();
        fork
    }

    fn credential_mode(&self) -> CredentialMode {
        CredentialMode::OAuth
    }
    fn oauth_account_label(&self) -> Option<String> {
        Some(self.current_label())
    }
    fn set_oauth_account(&self, label: Option<&str>) -> anyhow::Result<()> {
        self.set_account_pin(
            self.kind,
            label
                .map(|label| account_failover::pin_for_label(self.kind, label))
                .transpose()?,
        )
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        (kind == self.kind)
            .then(|| self.pin.read().unwrap().clone())
            .flatten()
    }

    fn set_account_pin(
        &self,
        kind: AccountProviderKind,
        pin: Option<AccountPin>,
    ) -> anyhow::Result<()> {
        if kind == self.kind {
            *self.pin.write().unwrap() = pin;
        }
        Ok(())
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        (kind == self.kind).then(|| self.current_label())
    }
}

/// One session: a MultiProvider whose Claude (and optionally OpenAI) slot is
/// a fake runtime tagged `session`.
fn account_session(
    world: &Arc<FakeAccountWorld>,
    session: &'static str,
    active: ActiveProvider,
    with_openai: bool,
) -> MultiProvider {
    let anthropic =
        FakeAccountRuntime::new(AccountProviderKind::Claude, session, Arc::clone(world));
    let openai = (with_openai || active == ActiveProvider::OpenAI).then(|| {
        FakeAccountRuntime::new(AccountProviderKind::OpenAi, session, Arc::clone(world))
            as Arc<dyn Provider>
    });
    MultiProvider {
        session_id: RwLock::new(None),
        anthropic: RwLock::new(Some(anthropic as Arc<dyn Provider>)),
        openai: RwLock::new(openai),
        copilot_api: RwLock::new(None),
        antigravity: RwLock::new(None),
        gemini: RwLock::new(None),
        cursor: RwLock::new(None),
        claude_code: RwLock::new(None),
        bedrock: RwLock::new(None),
        openrouter: RwLock::new(None),
        openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
        active_openai_compatible_profile: RwLock::new(None),
        active: RwLock::new(active),
        startup_notices: RwLock::new(Vec::new()),
        initial_provider: None,
        catalog_scope: next_catalog_scope(),
        routes_memo: std::sync::Mutex::new(None),
        post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        account_failover: Default::default(),
    }
}

/// Store `count` Claude accounts (claude-otter, claude-fox, claude-panda...).
fn store_claude_accounts(count: usize) -> Vec<String> {
    let expires = chrono::Utc::now().timestamp_millis() + 3_600_000;
    (0..count)
        .map(|index| {
            crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
                record_id: None,
                label: format!("seed-{index}"),
                access: format!("sk-ant-oat01-ACCT-{index}"),
                refresh: format!("refresh-{index}"),
                expires,
                email: Some(format!("user{index}@example.com")),
                subscription_type: None,
                scopes: Vec::new(),
            })
            .expect("store claude account")
        })
        .collect()
}

fn store_openai_accounts(count: usize) -> Vec<String> {
    let expires = chrono::Utc::now().timestamp_millis() + 3_600_000;
    (0..count)
        .map(|index| {
            crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
                record_id: None,
                label: format!("seed-{index}"),
                access_token: format!("acc-{index}"),
                refresh_token: format!("ref-{index}"),
                id_token: None,
                account_id: Some(format!("acct-{index}")),
                expires_at: Some(expires),
                email: Some(format!("o{index}@example.com")),
            })
            .expect("store openai account")
        })
        .collect()
}

fn write_provider_config(body: &str) {
    let jcode_home = jcode_env::var_os("JCODE_HOME").expect("test JCODE_HOME should be set");
    std::fs::write(
        std::path::PathBuf::from(jcode_home).join("config.toml"),
        format!("[provider]\n{body}\n"),
    )
    .expect("write test config.toml");
    crate::config::invalidate_config_cache();
}

const HOUR: i64 = 3600;

/// Moves the exhaustion ledger's clock on, just past a reset that many seconds
/// away. A real wait would need a short reset, and a slow run passes that
/// before the limit is even recorded.
fn pass_time(secs: i64) {
    let clock = &crate::provider::account_failover::CLOCK_AHEAD;
    clock.set(clock.get() + secs + 1);
}

fn reset_account_failover_globals() {
    crate::provider::account_failover::reset_account_exhaustion_for_tests();
    clear_all_provider_unavailability_for_account();
    for label in ["claude-otter", "claude-fox", "claude-panda"] {
        clear_provider_unavailable_for_label("claude", label);
    }
    for label in ["openai-otter", "openai-fox"] {
        clear_provider_unavailable_for_label("openai", label);
    }
}

fn with_account_failover_env<T>(f: impl FnOnce() -> T) -> T {
    with_clean_provider_test_env(|| {
        crate::provider::account_failover::CLOCK_AHEAD.set(0);
        reset_account_failover_globals();
        let result = f();
        reset_account_failover_globals();
        result
    })
}

fn complete_text(rt: &tokio::runtime::Runtime, provider: &MultiProvider) -> anyhow::Result<String> {
    let messages = billing_test_messages();
    rt.block_on(async {
        for _ in 0..4 {
            match provider.complete(&messages, &[], "", None).await {
                Ok(stream) => return drain_text(stream).await,
                Err(error) => {
                    let Some(prompt) = parse_failover_prompt_message(&error.to_string()) else {
                        return Err(error);
                    };
                    if prompt.from_provider != prompt.to_provider {
                        return Err(error);
                    }
                    let Some(route) = prompt.target_route else {
                        return Err(error);
                    };
                    provider.set_model(&route)?;
                }
            }
        }
        anyhow::bail!("fixture exceeded its approved account attempts")
    })
}

fn clock(unix: i64) -> String {
    crate::provider::account_failover::format_reset_clock(unix)
}

#[path = "account_rotation.rs"]
mod account_rotation;

#[path = "account_exhaustion.rs"]
mod account_exhaustion;

#[path = "exhaustion_file.rs"]
mod exhaustion_file;

// Reported bug: with the OpenAI account at its weekly limit, the ChatGPT web
// model failed with "openai-otter is out of usage". That route runs in the
// browser session and never spends the stored account's usage.

// Reported bug: an OpenAI account hit its limit, the usage reset early (a
// banked reset, or the window rolled over), and `/usage` showed it open
// again, yet every resume kept being skipped with "out of usage (resets
// 02:10)". The mark held the reported reset time and nothing re-read usage.
// A fresh snapshot confirming the account is open must clear the mark and
// the provider cooldown so the resume is actually sent.

include!("account_failover_api_pin.rs");
#[path = "quota_snapshot.rs"]
mod quota_snapshot;

#[path = "failover_cases_1_tests.rs"]
mod failover_cases_1;

#[test]
fn window_policy_gates_only_automatic_switches_to_the_same_provider() {
    use crate::provider::window_allows_automatic_switch as allows;
    for (from, target, policy, expected) in [
        (
            "Claude",
            "claude-oauth@work:claude-opus-4-6",
            Some(false),
            false,
        ),
        (
            "Claude",
            "anthropic-api:claude-opus-4-6",
            Some(false),
            false,
        ),
        ("OpenAI", "openai-oauth@b:gpt-5.4", Some(false), false),
        ("OpenAI", "openai-api:gpt-5.4", Some(false), false),
        (
            "Claude",
            "claude-oauth@work:claude-opus-4-6",
            Some(true),
            true,
        ),
        ("OpenAI", "openai-oauth@b:gpt-5.4", Some(true), true),
        // Cross-provider targets keep their own consent policy.
        ("Claude", "openai-oauth@b:gpt-5.4", Some(false), true),
        (
            "OpenAI",
            "claude-oauth@work:claude-opus-4-6",
            Some(false),
            true,
        ),
        ("Claude", "copilot:claude-opus-4-6", Some(false), true),
        ("Claude", "claude-code:claude-opus-4-6", Some(false), true),
        ("Copilot", "openai-oauth@b:gpt-5.4", Some(false), true),
    ] {
        assert_eq!(allows(from, target, policy), expected, "{from} -> {target}");
    }
}
