// Purpose: Filter the shared login catalog and initialize a distinct local flow for each login.
// Invariants: Only scriptable methods appear. API-key providers cannot begin a browser or device login.
// Outbound module/file tree:
// crates/jcode-sdk/src/auth/login.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/auth/response.rs
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/auth/login.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/auth/tests.rs
// └── crates/jcode-sdk/src/auth/tests/processes.rs
use super::*;

#[derive(Clone, Debug)]
pub struct AuthOptions {
    /// Trusted local executable. No shell is used.
    pub binary: PathBuf,
    /// Credential home. None inherits the current JCODE_HOME/default home.
    pub jcode_home: Option<PathBuf>,
    /// Native daemon socket, NOT the harness API socket.
    pub socket: Option<PathBuf>,
    /// Deadline per subprocess, including device-code polling.
    pub timeout: Duration,
}

impl Default for AuthOptions {
    fn default() -> Self {
        Self {
            binary: jcode_env::var_os("JCODE_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| "jcode".into()),
            jcode_home: None,
            socket: None,
            timeout: Duration::from_secs(900),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginMethod {
    OAuth,
    DeviceCode,
    ApiKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginProvider {
    pub id: &'static str,
    pub display_name: &'static str,
    pub detail: &'static str,
    pub method: LoginMethod,
}

fn supported(provider: LoginProviderDescriptor) -> Option<LoginProvider> {
    use LoginProviderTarget::*;
    let method = match provider.target {
        Claude | OpenAi | Gemini | Antigravity | Google => LoginMethod::OAuth,
        Copilot => LoginMethod::DeviceCode,
        ClaudeApiKey | OpenAiApiKey | OpenRouter | Cursor | Jcode => LoginMethod::ApiKey,
        // The harness key API currently supports only these catalog profiles.
        OpenAiCompatible(profile) if profile.id == "gemini-api" => LoginMethod::ApiKey,
        _ => return None,
    };
    Some(LoginProvider {
        id: provider.id,
        display_name: provider.display_name,
        detail: provider.menu_detail,
        method,
    })
}

#[derive(Clone, Debug)]
pub struct AuthClient {
    pub(super) options: AuthOptions,
}

impl AuthClient {
    pub fn new(options: AuthOptions) -> Self {
        Self { options }
    }

    /// Only methods implemented by the scriptable CLI or harness key API.
    /// Jcode subscription is API-key-only here, not its interactive device flow.
    pub fn providers(&self) -> Vec<LoginProvider> {
        jcode_provider_metadata::cli_login_providers()
            .into_iter()
            .filter_map(supported)
            .collect()
    }

    /// Resolve canonical IDs, shared aliases, or display names, then capability-filter.
    pub fn resolve_provider(&self, input: &str) -> Option<LoginProvider> {
        jcode_provider_metadata::resolve_login_provider_loose(input).and_then(supported)
    }

    /// Allocate a unique, cancellable login. Call `start` off the UI thread.
    /// For API-key entries use `JcodeClient::set_api_key`, not this method.
    pub fn begin(&self, provider: &str, account: Option<&str>) -> Result<AuthFlow> {
        let provider = self
            .resolve_provider(provider)
            .ok_or_else(|| invalid("Unsupported native login provider"))?;
        if provider.method == LoginMethod::ApiKey {
            return Err(invalid(
                "This provider uses the SDK API-key provisioning method",
            ));
        }
        if self.options.timeout.is_zero() {
            return Err(invalid("Login timeout must be greater than zero"));
        }
        if account.is_some_and(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
        {
            return Err(invalid("Invalid login account label"));
        }
        Ok(AuthFlow(Arc::new(FlowInner {
            options: self.options.clone(),
            provider: provider.id,
            account: account.map(str::to_owned),
            flow_id: uuid::Uuid::new_v4().simple().to_string(),
            cancelled: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            state: Mutex::new(State::Created),
            child: Mutex::new(None),
            callback: Mutex::new(None),
        })))
    }
}

impl Default for AuthClient {
    fn default() -> Self {
        Self::new(AuthOptions::default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthInputKind {
    CallbackUrl,
    AuthCode,
    AuthCodeOrCallbackUrl,
    DeviceCode,
}

/// Sensitive UI-only data. Deliberately not Debug or serializable.
pub struct AuthPrompt {
    pub auth_url: String,
    pub input_kind: AuthInputKind,
    pub user_code: Option<String>,
    pub expires_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthResult {
    /// Credentials were stored but CLI post-login validation failed.
    /// Do not retry the spent OAuth code. Refresh auth and offer model recovery.
    pub validation_warning: bool,
}
