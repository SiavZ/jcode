// Purpose: Keep retry payloads, transfer receipts, picker build results and command cache keys for later consumption.
// Invariants: Separate overload attempts from ordinary retries and retain route and input identity in cache signatures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile/owned.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/provider_recovery_status_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/history_previews.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/interrupted_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_classification.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_retry_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_terminal_retry_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
use super::*;

#[derive(Debug, Clone)]
pub(super) struct PendingRemoteMessage {
    pub(super) jarvis_voice: bool,
    pub(super) content: String,
    pub(super) images: Vec<(String, String)>,
    pub(super) is_system: bool,
    pub(super) system_reminder: Option<String>,
    pub(super) auto_retry: bool,
    pub(super) retry_attempts: u8,
    pub(super) retry_at: Option<Instant>,
    /// Turn-level resends after a provider overload. Kept apart from
    /// `retry_attempts` so ordinary retries never use up the overload
    /// schedule. Starts at 0 for every new turn.
    pub(super) overload_attempts: u8,
}

#[derive(Debug, Clone)]
pub(super) struct PendingSplitPrompt {
    pub(super) content: String,
    pub(super) images: Vec<(String, String)>,
}

pub(super) struct PendingLocalTransfer {
    pub(super) receiver: mpsc::Receiver<anyhow::Result<PreparedTransferSession>>,
}

/// A reasoning trace anchored in the transcript during the current turn
/// (`current` display mode). `wrapped_lines_at_anchor` snapshots the
/// transcript's total wrapped-line count when the trace anchored; once the
/// transcript grows a viewport past that point the trace is provably above
/// the tail-following viewport and can be removed with zero visible motion.
#[derive(Debug, Clone, Copy)]
pub(super) struct TurnReasoningTrace {
    pub(super) display_index: usize,
    pub(super) wrapped_lines_at_anchor: usize,
}

#[derive(Debug, Clone)]
pub(super) struct LocalRewindUndoSnapshot {
    pub(super) messages: Vec<StoredMessage>,
    pub(super) visible_message_count: usize,
}

#[derive(Debug, Clone)]
pub(super) struct PendingRemoteRewindNotice {
    pub(super) undo: bool,
    pub(super) message_index: Option<usize>,
    pub(super) changed_messages: usize,
}

pub(super) struct PendingSessionPickerLoad {
    pub(super) receiver: mpsc::Receiver<crate::tui::session_picker::SessionListUpdate>,
}

/// Session id, display messages, and rendered images from the fast-start thread.
pub(super) type StartupTranscript = (
    String,
    Vec<DisplayMessage>,
    Vec<crate::session::RenderedImage>,
);

pub(super) struct PendingModelPickerLoad {
    pub(super) request_id: u64,
    pub(super) signature: ModelPickerCacheSignature,
    #[allow(dead_code)] // kept for picker load timing diagnostics
    pub(super) picker_started: Instant,
    pub(super) receiver: mpsc::Receiver<anyhow::Result<ModelPickerRoutesResult>>,
    /// Write the normalized routes back into `remote_model_options` when the
    /// background build lands (remote hot path).
    pub(super) store_remote_routes: bool,
}

/// App-state snapshot the picker entry builder needs off the UI thread.
#[derive(Debug, Clone)]
pub(super) struct ModelPickerBuildContext {
    pub(super) is_remote: bool,
    pub(super) current_model: String,
    pub(super) current_provider: String,
    pub(super) remote_provider_name: Option<String>,
    pub(super) current_api_method: Option<String>,
    pub(super) serverless_account_key: Option<String>,
    pub(super) recent_authenticated_provider: Option<String>,
}

pub(super) enum ModelPickerBuildOutcome {
    Empty,
    Built {
        entries: Vec<crate::tui::PickerEntry>,
        model_count: usize,
        routes: Vec<crate::provider::ModelRoute>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ModelPickerCacheSignature {
    pub(super) is_remote: bool,
    pub(super) provider_name: String,
    pub(super) current_model: String,
    pub(super) serverless_account_key: Option<String>,
    pub(super) config_default_model: Option<String>,
    pub(super) config_default_provider: Option<String>,
    pub(super) reasoning_effort: Option<String>,
    pub(super) available_efforts: Vec<String>,
    pub(super) simplified_model_picker: bool,
    pub(super) catalog_revision: u64,
    pub(super) remote_provider_name: Option<String>,
    pub(super) remote_available_len: usize,
    pub(super) remote_available_first: Option<String>,
    pub(super) remote_available_last: Option<String>,
    pub(super) remote_routes_len: usize,
    pub(super) remote_routes_first: Option<String>,
    pub(super) remote_routes_last: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ModelPickerCache {
    pub(super) signature: ModelPickerCacheSignature,
    pub(super) entries: Vec<crate::tui::PickerEntry>,
    pub(super) route_count: usize,
    pub(super) model_count: usize,
}

pub(super) struct ModelPickerRoutesResult {
    pub(super) outcome: ModelPickerBuildOutcome,
}

#[derive(Debug, Clone)]
pub(super) struct PreparedTransferSession {
    pub(super) session_id: String,
    pub(super) session_name: String,
}

#[derive(Debug, Clone)]
pub(super) struct PendingProviderFailover {
    pub(super) prompt: crate::provider::ProviderFailoverPrompt,
    pub(super) deadline: Instant,
    /// Remote sessions only: the failed turn's payload, resent through the
    /// server once it confirms the switch.
    pub(super) remote_resend: Option<FallbackResendPayload>,
}

#[derive(Debug, Clone)]
pub(super) struct AutomaticFailoverAttempt {
    /// A quota failure exhausts a login, not just one of its models. The
    /// first failed account is not itself a target and must be remembered too.
    pub(super) exhausted_account: Option<String>,
    pub(super) target: String,
}

/// An interactive "switch to the next best model/method and resend" offer shown
/// after a provider turn error (auth failure, broken API key, rate limit, etc.).
///
/// Unlike [`PendingProviderFailover`], this is a manual, keypress-activated
/// affordance and can switch between *auth methods on the same provider* (e.g.
/// fall back from a broken `claude-api` key to a working `claude-oauth` login),
/// which is exactly the case automatic cross-provider failover cannot handle.
#[derive(Debug, Clone)]
pub(super) struct PendingFallbackOffer {
    /// The route selection to apply when the user accepts the offer.
    pub(super) selection: crate::provider::RouteSelection,
    /// Short human label for the target (e.g. "claude-sonnet-4 via OAuth").
    pub(super) target_label: String,
    /// Short label for what just failed (e.g. "Claude via API key").
    pub(super) from_label: String,
    /// Remote sessions only: the failed turn's payload, captured before error
    /// cleanup clears it, so accepting the offer can resend it on the new
    /// route. Local sessions resend via `pending_turn` instead.
    pub(super) remote_resend: Option<FallbackResendPayload>,
}

/// The failed remote turn's payload, held by a [`PendingFallbackOffer`] so a
/// one-keypress accept can resend it after the route switch completes.
#[derive(Debug, Clone)]
pub(super) struct FallbackResendPayload {
    /// Automatic retry budget already spent by this turn, across routes.
    pub(super) retry_attempts: u8,
    /// Expanded message content that was sent to the server.
    pub(super) content: String,
    /// Image and video attachments that accompanied the message.
    pub(super) images: Vec<(String, String)>,
    /// Whether the failed send was a system continuation (poke/reminder).
    pub(super) is_system: bool,
    /// Whether the failed send was flagged for automatic retries.
    pub(super) auto_retry: bool,
    /// Hidden system reminder that accompanied the message, if any.
    pub(super) system_reminder: Option<String>,
    /// The raw prompt the user typed, when known. Used to de-duplicate the
    /// input box (the error path restores the prompt there) on accept.
    pub(super) raw_input: Option<String>,
}

/// An interactive "let a jcode agent merge the diverged update for you" offer.
///
/// Surfaced when an update fails because the local checkout and upstream have
/// diverged (a fast-forward pull is impossible). Accepting it spawns a fresh
/// jcode session, pre-loaded with a prompt to reconcile the branches, instead of
/// silently giving up and continuing on the old version.
#[derive(Debug, Clone)]
pub(super) struct PendingMergeOffer {
    /// Repository whose local/upstream branches diverged, if known. Used as the
    /// spawned agent's working directory and named in its prompt.
    pub(super) repo_dir: Option<std::path::PathBuf>,
    /// The raw update-failure detail, shown to the user and the merge agent.
    pub(super) detail: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct CommandCandidatesCache {
    pub(super) candidates: Vec<(String, &'static str)>,
}

/// Memoized result of [`App::command_suggestions`] for one exact input buffer.
///
/// The suggestion list is read up to eight times per rendered frame (input
/// box, hint line, shell-mode routing, key handling, debug capture). Each
/// uncached call re-ranks ~120 registered commands plus skills, allocating a
/// lowercased `String` per candidate, and some prefixes (`/goals show `) hit
/// the disk. Caching on the exact input plus the small amount of state that
/// can change the answer collapses that to one computation per distinct
/// input.
#[derive(Clone, Debug)]
pub(super) struct CommandSuggestionsCache {
    /// Exact (untrimmed) input buffer the suggestions were computed from.
    pub(super) input: String,
    /// Guard state that changes the answer independently of `input`, so a
    /// stale entry can never outlive a prompt/picker transition.
    pub(super) signature: CommandSuggestionsSignature,
    /// Frame epoch the entry was built in. The suggestion list also depends on
    /// mutable session data (rewind target count, model catalogs, skills,
    /// goals on disk) that is impractical to enumerate in a signature, so the
    /// memo is deliberately scoped to a single frame: it collapses the ~8
    /// reads per frame into one computation and never survives into the next.
    pub(super) epoch: u64,
    pub(super) suggestions: Vec<(String, &'static str)>,
}

/// Non-input state that [`App::command_suggestions`] branches on before it
/// ever consults the input buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CommandSuggestionsSignature {
    pub(super) pending_login: bool,
    pub(super) pending_account_input: bool,
    pub(super) pending_ssh_remote_name: bool,
    /// `Some(kind)` while an inline picker preview is open, which suppresses
    /// the textual suggestion list for the matching command.
    pub(super) inline_preview_kind: Option<crate::tui::PickerKind>,
}
