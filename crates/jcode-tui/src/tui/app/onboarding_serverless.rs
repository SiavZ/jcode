// Purpose: Model signup options, email verification state, asynchronous results and the rendered serverless page.
// Invariants: Share the result slot across cloned views and keep the displayed free allowance consistent.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-base/src/account_login.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
//! Onboarding page: turn on the serverless Jcode runtime.
//!
//! Shown once, after the user has a working model login. Serverless needs a
//! Jcode account, so the page creates one in place: pick an email we detected
//! from another tool's login, type a different one, or continue with Google in
//! the browser. A six-digit code proves the email, the backend creates the
//! account on first verify, and the account starts with the free monthly
//! serverless session hours. Local sessions remain unrestricted. Tools still
//! run on the user's own computer by default.
//!
//! Skipping is allowed but labelled "not recommended". The choice is saved to
//! `features.serverless` so the page never shows again. Rehearsals
//! (`--onboarding-sim`, Alt+5) never send email, call the account API, or save.
#[path = "onboarding_serverless_part_01.rs"]
mod signup;
use std::sync::{Arc, Mutex};

/// Free serverless session hours every account gets per month. Shown on the
/// page. Metering is enforced server side.
pub(crate) const SERVERLESS_FREE_HOURS_PER_MONTH: u32 = 50;

/// What a background account request reported back.
#[derive(Debug, Clone)]
pub(crate) enum ServerlessAsync {
    /// The sign-in email was sent.
    CodeSent(crate::account_login::EmailLogin),
    /// The account is created/signed in and its key is saved.
    SignedIn { email: String },
    /// The typed code was wrong.
    BadCode { attempts_remaining: Option<u32> },
    /// The code expired or was used up. Back to email entry.
    Expired,
    /// Something failed. Message is safe to show.
    Failed(String),
}

/// Result slot a background task fills and the tick drains.
#[derive(Clone, Default)]
pub(crate) struct AsyncSlot(
    Arc<Mutex<Option<ServerlessAsync>>>,
    Arc<Mutex<Option<tokio::task::AbortHandle>>>,
);

impl AsyncSlot {
    fn cancel(&mut self) {
        if let Some(task) = self.1.lock().unwrap_or_else(|e| e.into_inner()).take() {
            task.abort();
        }
        *self = Self::default();
    }

    fn spawn<F>(&self, handle: &tokio::runtime::Handle, fut: F)
    where
        F: std::future::Future<Output = ServerlessAsync> + Send + 'static,
    {
        let slot = self.clone();
        let task = handle.spawn(async move {
            slot.put(fut.await);
        });
        *self.1.lock().unwrap_or_else(|e| e.into_inner()) = Some(task.abort_handle());
    }

    fn put(&self, value: ServerlessAsync) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(value);
        }
    }

    fn take(&self) -> Option<ServerlessAsync> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }
}

impl std::fmt::Debug for AsyncSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AsyncSlot")
    }
}

/// Slots are compared by identity so `OnboardingPhase` can stay `Eq`.
impl PartialEq for AsyncSlot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for AsyncSlot {}

/// One choosable row on the first serverless screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServerlessOption {
    /// Use an email detected from another tool's login.
    Email { email: String, sources: String },
    /// Already signed in to a Jcode account: just turn serverless on.
    UseAccount { email: String },
    /// Type a different email.
    OtherEmail,
    /// Sign in with Google in the browser (device approval page).
    Google,
    /// Keep sessions local only.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServerlessStep {
    Choose,
    EnterEmail,
    EnterCode {
        email: String,
    },
    /// Waiting on a browser approval (Google).
    Browser,
}

/// State for the serverless onboarding page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerlessPage {
    pub(crate) step: ServerlessStep,
    pub(crate) options: Vec<ServerlessOption>,
    pub(crate) cursor: usize,
    pub(crate) input: String,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
    pub(crate) slot: AsyncSlot,
    login: Option<LoginHandle>,
}

/// Wraps the in-memory email login secret so the page can stay `Eq`.
#[derive(Debug, Clone)]
struct LoginHandle(crate::account_login::EmailLogin);
impl PartialEq for LoginHandle {
    fn eq(&self, other: &Self) -> bool {
        self.0.email() == other.0.email()
    }
}

impl Eq for LoginHandle {}

impl ServerlessPage {
    pub(crate) fn new(signed_in_as: Option<String>, detected: Vec<(String, String)>) -> Self {
        let mut options = Vec::new();
        if let Some(email) = signed_in_as {
            options.push(ServerlessOption::UseAccount { email });
        } else {
            for (email, sources) in detected.into_iter().take(3) {
                options.push(ServerlessOption::Email { email, sources });
            }
            options.push(ServerlessOption::OtherEmail);
            options.push(ServerlessOption::Google);
        }
        options.push(ServerlessOption::Skip);
        Self {
            step: ServerlessStep::Choose,
            options,
            cursor: 0,
            input: String::new(),
            busy: false,
            error: None,
            slot: AsyncSlot::default(),
            login: None,
        }
    }

    pub(crate) fn view(&self) -> crate::tui::ServerlessView {
        use crate::tui::ServerlessViewStep as V;
        crate::tui::ServerlessView {
            step: match &self.step {
                ServerlessStep::Choose => V::Choose,
                ServerlessStep::EnterEmail => V::EnterEmail,
                ServerlessStep::EnterCode { email } => V::EnterCode {
                    email: email.clone(),
                },
                ServerlessStep::Browser => V::Browser,
            },
            options: self
                .options
                .iter()
                .map(|option| match option {
                    ServerlessOption::Email { email, sources } => {
                        (email.clone(), format!("from {sources}"), false)
                    }
                    ServerlessOption::UseAccount { email } => (
                        format!("Turn on for {email}"),
                        "(recommended)".into(),
                        false,
                    ),
                    ServerlessOption::OtherEmail => {
                        ("Use a different email".into(), String::new(), false)
                    }
                    ServerlessOption::Google => {
                        ("Continue with Google".into(), "opens browser".into(), false)
                    }
                    ServerlessOption::Skip => (
                        "No, keep everything local".into(),
                        "(not recommended)".into(),
                        true,
                    ),
                })
                .collect(),
            cursor: self.cursor,
            input: self.input.clone(),
            busy: self.busy,
            error: self.error.clone(),
            free_hours: SERVERLESS_FREE_HOURS_PER_MONTH,
        }
    }

    pub(crate) fn current(&self) -> &ServerlessOption {
        &self.options[self.cursor.min(self.options.len() - 1)]
    }
}
