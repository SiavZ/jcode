// Purpose: Describe voice previews, history search, login choices, import rows and serverless onboarding steps.
// Invariants: Keep display state independent of credential storage and wrap login navigation in both directions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/onboarding_views.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden/golden_screens.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/voice_input/preview.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// └── crates/jcode-tui/src/tui/render_state.rs
/// Live voice input shown inside the composer: a waveform row above the
/// prompt and the in-progress transcript as ghost text after the cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceComposerPreview {
    pub recording: bool,
    pub elapsed_secs: u64,
    /// Recent RMS levels, oldest first.
    pub levels: Vec<f32>,
    pub live: String,
    /// Trailing key hint, e.g. `Ctrl+Space send · Esc cancel`.
    pub hint: String,
}

/// Render snapshot of the Ctrl+R reverse prompt-history search overlay.
/// `matches` are single-line previews, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptHistorySearchView {
    pub query: String,
    pub matches: Vec<String>,
    pub selected: usize,
}

/// Choice highlighted on the fresh-install login screen (when no importable
/// external logins were found).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingLoginChoice {
    OpenAi,
    Claude,
    ApiKey,
    Skip,
}

impl OnboardingLoginChoice {
    pub const ALL: [Self; 4] = [Self::OpenAi, Self::Claude, Self::ApiKey, Self::Skip];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Claude => "Claude",
            Self::ApiKey => "API key",
            Self::Skip => "Skip",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::OpenAi => Self::Claude,
            Self::Claude => Self::ApiKey,
            Self::ApiKey => Self::Skip,
            Self::Skip => Self::OpenAi,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::OpenAi => Self::Skip,
            Self::Claude => Self::OpenAi,
            Self::ApiKey => Self::Claude,
            Self::Skip => Self::ApiKey,
        }
    }
}

/// What the first-run onboarding welcome screen should render in its body,
/// driven by the active onboarding flow phase. `Suggestions` is the default
/// resting state (the starter prompt cards).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnboardingWelcomeKind {
    /// Ask the user to log in first. Shown on a fresh install that booted
    /// without working credentials.
    ///
    /// When `import` is `Some`, we detected importable external logins and are
    /// walking the user through them one at a time (a yes/no prompt per login).
    /// When `None` and `importing` is false, there was nothing to import and the
    /// card points the user at the provider picker. When `None` and `importing`
    /// is true, the user just committed the import and it is running, so the card
    /// shows an "Importing your logins..." progress state. When `error` is
    /// `Some`, a prior import failed and the recovery copy explains what went
    /// wrong plus the concrete next step.
    Login {
        import: Option<LoginImportPrompt>,
        importing: bool,
        error: Option<String>,
        /// When a prior import failed and we detected a coding agent the user
        /// recently used, its display label (e.g. "Codex"). The recovery screen
        /// offers "Press H to have <label> help fix this". `None` hides that
        /// option.
        repair_agent_label: Option<String>,
    },
    /// Ask the user how they want to log in (no detected imports): OpenAI,
    /// Claude, API key, or Skip.
    LoginOpenAi { choice: OnboardingLoginChoice },
    /// "Continue where you left off in <cli>?" with a highlightable Yes/No
    /// selector and a live decision countdown (seconds remaining).
    ContinuePrompt {
        cli_label: String,
        yes_highlighted: bool,
        seconds_left: u64,
    },
    /// Turn on the serverless runtime by creating a Jcode account.
    Serverless(ServerlessView),
    /// The starter prompt-suggestion cards (default).
    Suggestions,
}

/// Render snapshot of the serverless onboarding page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerlessView {
    pub step: ServerlessViewStep,
    /// (label, caption, is_skip) per choosable row.
    pub options: Vec<(String, String, bool)>,
    pub cursor: usize,
    pub input: String,
    pub busy: bool,
    pub error: Option<String>,
    pub free_hours: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerlessViewStep {
    Choose,
    EnterEmail,
    EnterCode { email: String },
    Browser,
}

/// Render-friendly snapshot of the single-screen login-import checkbox list.
/// Carries every detected login plus which ones are checked and which row the
/// cursor is on, so the welcome card can draw the whole list at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginImportPrompt {
    /// One entry per detected login, in display order.
    pub rows: Vec<LoginImportRow>,
    /// Index of the row the cursor is currently on.
    pub cursor: usize,
    /// When `true`, the navigable "Continue" pill is focused. On the summary
    /// screen this is the preselected default; in choose mode it means focus is
    /// on the pill rather than a login row, so Enter commits the import.
    pub continue_focused: bool,
    /// `false` = the default summary screen (detected logins listed read-only,
    /// with Continue / Choose pills). `true` = the per-login checkbox list.
    pub choosing: bool,
    /// Which summary pill is focused (only meaningful when `choosing` is false).
    pub summary_pill: ImportSummaryPill,
    /// `Some` while the telemetry settings sub-page is open, holding the
    /// highlighted choice.
    pub telemetry: Option<TelemetryPage>,
    /// Whether the environment (JCODE_NO_TELEMETRY / DO_NOT_TRACK) already
    /// forces telemetry off, so the sub-page should say so.
    pub telemetry_env_forced_off: bool,
    /// How many rows are currently checked for import.
    pub checked_count: usize,
    /// Seconds left before the screen auto-imports all checked logins.
    pub seconds_left: u64,
}

/// The actions on the import summary screen, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSummaryPill {
    /// Import everything we detected (default).
    Continue,
    /// Open the per-login checkbox list to import fewer logins.
    ImportLess,
    /// Open the telemetry settings sub-page.
    Telemetry,
}

/// The telemetry settings sub-page: a Continue button (row 0) followed by one
/// checkbox per [`crate::telemetry::TelemetryCategory`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryPage {
    /// 0 = Continue, 1.. = category rows.
    pub cursor: usize,
    pub checked: [bool; 6],
}

/// One row in the login-import checkbox list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginImportRow {
    /// Human-readable provider summary (e.g. "OpenAI/Codex").
    pub provider_summary: String,
    /// Where the credentials came from (e.g. "Codex auth.json").
    pub source_name: String,
    /// Whether this login is checked for import.
    pub checked: bool,
}
