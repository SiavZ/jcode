// Purpose: Route application events to broadcast listeners and reserved runtime deliveries.
// Invariants: Hold activity until delivery drops, fence publication against idle checks and coalesce model updates.
// Outbound module/file tree:
// crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/bus/tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/catalog_generation.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/bus.rs
// ├── ./crates/jcode-app-core/src/{agent.rs, server.rs, serverless_todos.rs, session_rebuild.rs}
// ├── ./crates/jcode-app-core/src/agent/{handoff_deadline_cleanup_tests.rs, handoff_live_output_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{model_usage_tests.rs, tool_handoff_contract_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_network_recovery_blocking.rs, turn_streaming_mpsc_handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{session_options.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/server/{account_switch.rs, background_notification_tests.rs, background_progress.rs}
// ├── ./crates/jcode-app-core/src/server/{background_task_event_tests.rs, background_tasks.rs, background_wake.rs}
// ├── ./crates/jcode-app-core/src/server/{background_wake_tests.rs, bus_monitor.rs, client_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_events.rs, client_lifecycle_part_05_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_runtime.rs, client_lifecycle_session.rs, client_lifecycle_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_await.rs, credential_watch.rs, file_activity.rs, file_activity_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery_tests.rs, lifecycle.rs, live_context_tests.rs, maintenance.rs}
// ├── ./crates/jcode-app-core/src/server/{model_refresh.rs, provider_control.rs, provider_control_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_host.rs, runtime_upgrade.rs, runtime_upgrade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_owner_tests.rs, swarm_status.rs, t3_delivery_tests.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_snapshot.rs}
// ├── ./crates/jcode-app-core/src/server/comm_await/{watcher.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_dependencies.rs, await_recovery_spam.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_resume_expired.rs, await_upgrade_background.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{diagnostics.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer_tests/{admission.rs}
// ├── ./crates/jcode-app-core/src/server/headless_live_turn_tests/{release_races.rs, wake_delivery.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{auth_change.rs, deferred_operations.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{auth_selection.rs, broadcast.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs, refresh_order.rs, route_selection.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/state/{swarm.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{exec_worker_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation.rs, swarm.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm/{status.rs}
// ├── ./crates/jcode-app-core/src/tool/apply_patch/{report.rs} ./crates/jcode-app-core/src/tool/{bash.rs}
// ├── ./crates/jcode-app-core/src/tool/{bash_promoted_tests.rs, bash_tests.rs, batch.rs, bg.rs, bg_delivery.rs}
// ├── ./crates/jcode-app-core/src/tool/{bg_delivery_tests.rs, edit.rs, goal.rs, panel_tests.rs, read.rs, remote_exec_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{side_panel.rs, todo.rs, todo_execution_tests.rs, write.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{client_identity.rs, progress_parsing.rs, session_environment.rs}
// ├── ./crates/jcode-app-core/src/tool/bridge_reload/{tests.rs} ./crates/jcode-app-core/src/tool/policy/{sandbox_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{tests.rs} ./crates/jcode-app-core/src/tool/selfdev/{mod.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{reconcile_bootstrap_tests.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/todo/{execution.rs} ./crates/jcode-app-core/src/update/{checks.rs}
// ├── ./crates/jcode-base/src/{applets.rs, background.rs, lib.rs, todo.rs, todo_native_tests.rs}
// ├── ./crates/jcode-base/src/background/{adopted_output_tests.rs, adoption.rs, cancellation.rs, claim_tests.rs, cleanup.rs}
// ├── ./crates/jcode-base/src/background/{delivery.rs, elapsed_review.rs, handoff_exit_tests.rs, model.rs, reconciliation.rs}
// ├── ./crates/jcode-base/src/background/{registration.rs, reload.rs, responsiveness_tests.rs, snapshots.rs}
// ├── ./crates/jcode-base/src/background/{stall_watchdog.rs, status.rs, tests.rs, transaction_tests.rs}
// ├── ./crates/jcode-base/src/background/reload/{tests.rs} ./crates/jcode-base/src/background/tests/{cancellation.rs}
// ├── ./crates/jcode-base/src/background/tests/{progress.rs, recovery.rs} ./crates/jcode-base/src/bus/{tests.rs}
// ├── ./crates/jcode-base/src/compaction/{strategy.rs, summary_generation.rs}
// ├── ./crates/jcode-base/src/mcp/{channel_project_tests.rs, client.rs, manager_channel_tests.rs}
// ├── ./crates/jcode-base/src/message/tests/{notifications.rs} ./crates/jcode-base/src/provider/{chatgpt_web_instance.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_updates.rs} ./crates/jcode-base/src/provider/startup/{refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{anthropic_scopes.rs} ./crates/jcode-base/src/todo/{persistence.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{lib.rs} ./crates/jcode-provider-copilot-runtime/src/{lifecycle.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{browser_catalog_refresh.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{web_catalog_notification.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{background_refresh.rs, profile_refresh.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{activation.rs, auth_copilot.rs, auth_muse.rs, azure.rs, compatible_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{completion.rs, external_import.rs, google_oauth.rs, grok_build.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{jcode_account.rs, key_detection.rs, login_input.rs, muse_stale_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_tests.rs, openai_oauth.rs, profile_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_management.rs, auth_antigravity_cli.rs, auth_claude_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli_control.rs, auth_subscription_status.rs, binary_watch.rs, commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_manual_subagent.rs, input.rs, jarvis_listen.rs, local.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_commands.rs, prelude.rs, productivity.rs, remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/{run_shell_remote_execution.rs, state_ui_panels.rs, turn.rs, turn_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{navigation.rs} ./crates/jcode-tui/src/tui/app/helpers/{git_cache.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard.rs, shell_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/local/{background_delivery_tests.rs, events.rs}
// ├── ./crates/jcode-tui/src/tui/app/misc_ui/{throughput.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{imports.rs, readiness.rs, validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs} ./crates/jcode-tui/src/tui/app/run_shell/{execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{command_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_image_selection.rs, oauth_login_progress.rs, remote_startup_input_04.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{state_model_poke_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{import_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{part_01.rs, part_01_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{startup_update_progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{catalog_failures.rs, cerebras_login.rs, login_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/voice_input/{voice_history.rs} ./crates/jcode-tui/src/tui/app/turn/{execute.rs}
// ├── ./crates/jcode-tui/src/tui/app/update_sim/{progress.rs} ./crates/jcode-tui/src/tui/{cloud_git.rs, cloud_status.rs}
// ├── ./crates/jcode-tui/src/tui/{mermaid.rs, render_state.rs} ./crates/jcode-tui/src/tui/ui_inline_image/{payloads.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image/{prewarm.rs} ./src/cli/commands/{run_agent.rs}
// └── ./src/cli/commands/tests/{run_dependencies.rs} ./src/cli/commands/todo_followup/{todo_state.rs}
mod payloads;
pub use payloads::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
#[derive(Clone, Debug)]
pub enum BusEvent {
    ToolUpdated(ToolEvent),
    TodoUpdated(TodoEvent),
    /// A session's stored todo list, plan or goals were rewritten. Carries the
    /// session id. Unlike `TodoUpdated` this fires for every writer, and only
    /// client connections consume it, to push a fresh snapshot to windows
    /// showing that session.
    TodoStateStored(String),
    /// The coordinator changed a lane a worker owns; the worker's todo list
    /// was rewritten to match and the worker should be told.
    LaneEdited(LaneEdited),
    SubagentStatus(SubagentStatus),
    ManualToolCompleted(ManualToolCompleted),
    BatchProgress(BatchProgress),
    /// File was touched by an agent (for swarm conflict detection)
    FileTouch(FileTouch),
    /// Streaming output tail from a swarm worker, for inline gallery viewports.
    SwarmOutputTail(SwarmOutputTail),
    /// Background task completed
    BackgroundTaskCompleted(BackgroundTaskCompleted),
    /// Background task reported progress
    BackgroundTaskProgress(BackgroundTaskProgressEvent),
    /// Background task stall watchdog fired: no output/progress for its window
    BackgroundTaskStalled(BackgroundTaskStalled),
    /// A backgrounded `swarm await_members` watcher reached a terminal result.
    SwarmAwaitCompleted(SwarmAwaitCompleted),
    /// A spawned worker finished and its owner needs to coordinate next steps.
    SwarmWorkerReported(SwarmWorkerReported),
    /// An MCP channel server delivered a message for its owning session.
    PeerMessageReceived(PeerMessageReceived),
    ProviderTurnStarted(ProviderTurnStarted),
    /// Usage report fetched from providers
    UsageReport(Vec<jcode_usage_types::ProviderUsage>),
    /// Progressive usage report update while providers are still loading
    UsageReportProgress(jcode_usage_types::ProviderUsageProgress),
    /// OAuth/login flow completed in the background
    LoginCompleted(LoginCompleted),
    SavedAccountLoginCompleted(SavedAccountLoginCompleted),
    /// First-run onboarding finished validating the auto-selected default model.
    OnboardingModelValidated(OnboardingModelValidated),
    /// Local `!cmd` shell command completed from the input line
    InputShellCompleted(InputShellCompleted),
    /// Clipboard paste/image URL work completed off the UI thread
    ClipboardPasteCompleted(ClipboardPasteCompleted),
    /// Local model catalog refresh completed off the UI thread
    ModelRefreshCompleted(ModelRefreshCompleted),
    /// UI-visible runtime activity from auth/catalog/background operations.
    UiActivity(UiActivity),
    /// Local git status command completed off the UI thread
    GitStatusCompleted(GitStatusCompleted),
    /// Update check status from background thread
    UpdateStatus(UpdateStatus),
    /// Interactive client update status for a specific session
    SessionUpdateStatus(SessionUpdateStatus),
    /// External dictation command completed with transcript text
    DictationCompleted {
        dictation_id: String,
        session_id: Option<String>,
        text: String,
        mode: crate::protocol::TranscriptMode,
    },
    /// External dictation command failed
    DictationFailed {
        dictation_id: String,
        session_id: Option<String>,
        message: String,
    },
    /// Built-in voice input has new state (meter level, partial transcript,
    /// or a final result). The owning client polls its recording on receipt.
    VoiceInputWake,
    /// Background compaction task finished (check_and_apply should be called)
    CompactionFinished,
    /// Provider's available models list may have changed
    ModelsUpdated,
    /// A single route's usage changed. Carries its snapshot so busy agents do
    /// not prevent clients from refreshing cached picker metadata.
    ModelUsageUpdated(Box<crate::provider::ModelRoute>),
    /// Synchronous provider activation after a login/import has completed, so
    /// the model picker can stop hiding the stale pre-auth catalog.
    AuthCatalogRefreshReady,
    /// Credentials changed (login, account switch, or an external edit of a
    /// credential file). The server forwards this to every connected client
    /// so turns held on the previous account's limit resend promptly.
    CredentialsChanged {
        provider: Option<String>,
        /// Stored account label whose credentials changed. `None` = unknown/any.
        account_label: Option<String>,
    },
    /// A background provider setup task selected a model for this session.
    ProviderModelActivated {
        session_id: String,
        model: String,
        provider_key: Option<String>,
        message: String,
        open_picker: bool,
    },
    /// Side panel pages were updated for a session
    SidePanelUpdated(SidePanelUpdated),
    AppletsUpdated(AppletsUpdated),
    /// Deferred Mermaid rendering completed and cached content may now be visible
    MermaidRenderCompleted,
    /// The TUI's background git-status probe produced a value that differs
    /// from the cached one, so the branch/dirty/commit chrome needs a repaint
    /// now rather than at the next unrelated redraw.
    GitInfoRefreshed,
    /// A client reload candidate binary was published (inotify). Clients
    /// re-exec onto it once idle so every session follows hot reloads.
    ClientBinaryChanged,
    /// Productivity report finished generating off the UI thread
    ProductivityReportReady(ProductivityReportReady),
}

impl BusEvent {
    /// Owner of server-consumed continuation effects. Unknown ownership stays
    /// global rather than being guessed from the publisher's current turn.
    pub fn runtime_session_id(&self) -> Option<&str> {
        match self {
            Self::FileTouch(event) => Some(&event.session_id),
            Self::LaneEdited(event) => Some(&event.worker),
            Self::BackgroundTaskCompleted(event) => Some(&event.session_id),
            Self::BackgroundTaskProgress(event) => Some(&event.session_id),
            Self::BackgroundTaskStalled(event) => Some(&event.session_id),
            Self::SwarmAwaitCompleted(event) => Some(&event.session_id),
            Self::SwarmWorkerReported(event) => Some(&event.session_id),
            Self::PeerMessageReceived(event) => Some(&event.session_id),
            Self::ProviderTurnStarted(event) => Some(&event.session_id),
            Self::UiActivity(event) => event.session_id.as_deref(),
            Self::ToolUpdated(event) => Some(&event.session_id),
            Self::SubagentStatus(event) => Some(&event.session_id),
            Self::BatchProgress(event) => Some(&event.session_id),
            Self::TodoUpdated(event) => Some(&event.session_id),
            Self::SwarmOutputTail(event) => Some(&event.session_id),
            _ => None,
        }
    }
}

/// A server delivery remains pending until dispatch, including any queue write,
/// finishes. Receiving the event alone must not release the idle-upgrade fence.
#[derive(Clone)]
pub struct RuntimeBusDelivery {
    pub event: BusEvent,
    _pending: Arc<PendingRuntimeDelivery>,
    // Reserve at publication, not receipt. A detached callback queued after
    // its parent exits must still exclude transfer of its owning session.
    _activity: Option<Arc<crate::runtime_activity::ActivityReservation>>,
}

struct PendingRuntimeDelivery(Arc<AtomicUsize>);

impl Drop for PendingRuntimeDelivery {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Bus {
    sender: broadcast::Sender<BusEvent>,
    runtime_pending: Arc<AtomicUsize>,
    runtime_epoch: AtomicUsize,
    runtime_publication: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<RuntimeBusDelivery>>>,
    /// Debounce state for [`Bus::publish_models_updated`]. Per-instance (not a
    /// global static) so tests can exercise coalescing on a private bus
    /// without racing other tests that publish to the global bus.
    models_updated_state: std::sync::Arc<Mutex<ModelsUpdatedPublishState>>,
}

const MODELS_UPDATED_DEBOUNCE: Duration = Duration::from_millis(750);

fn latest_update_status() -> &'static Mutex<Option<UpdateStatus>> {
    static STATE: OnceLock<Mutex<Option<UpdateStatus>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(None))
}

#[derive(Default)]
struct ModelsUpdatedPublishState {
    last_published_at: Option<Instant>,
    publish_pending: bool,
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_models_updated_publish_state_for_tests() {
    let mut state = Bus::global()
        .models_updated_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *state = ModelsUpdatedPublishState::default();
}

impl Bus {
    pub fn global() -> &'static Bus {
        static INSTANCE: OnceLock<Bus> = OnceLock::new();
        INSTANCE.get_or_init(Bus::new)
    }

    /// A standalone bus with its own subscribers and debounce state. Used by
    /// tests; production code shares [`Bus::global`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_isolated_for_tests() -> std::sync::Arc<Bus> {
        std::sync::Arc::new(Bus::new())
    }

    fn new() -> Bus {
        let (sender, _) = broadcast::channel(256);
        Bus {
            sender,
            runtime_pending: Arc::new(AtomicUsize::new(0)),
            runtime_epoch: AtomicUsize::new(0),
            runtime_publication: Mutex::new(Vec::new()),
            models_updated_state: std::sync::Arc::new(Mutex::new(
                ModelsUpdatedPublishState::default(),
            )),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BusEvent> {
        self.sender.subscribe()
    }

    pub fn subscribe_runtime(&self) -> tokio::sync::mpsc::UnboundedReceiver<RuntimeBusDelivery> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.runtime_publication
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(sender);
        receiver
    }

    /// Final synchronous exec fence. Never retain this across an await or a
    /// checkpoint, since either could publish. Events accepted before this
    /// fence must finish dispatch first; a later publisher cannot return until
    /// the replacement decision has completed.
    pub fn runtime_delivery_checkpoint(&self) -> Option<usize> {
        let _publication = self.runtime_publication.try_lock().ok()?;
        (self.runtime_pending.load(Ordering::SeqCst) == 0)
            .then(|| self.runtime_epoch.load(Ordering::SeqCst))
    }

    pub fn try_runtime_delivery_idle(&self, checkpoint: usize) -> Option<impl Drop + '_> {
        let publication = self.runtime_publication.try_lock().ok()?;
        if self.runtime_pending.load(Ordering::SeqCst) != 0
            || self.runtime_epoch.load(Ordering::SeqCst) != checkpoint
        {
            return None;
        }
        Some(publication)
    }

    pub fn publish(&self, event: BusEvent) {
        let mut publication = self
            .runtime_publication
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Only server-consumed events need reliable delivery. Do not retain
        // ignored UI-only payloads in the runtime continuation queue.
        if matches!(
            &event,
            BusEvent::FileTouch(_)
                | BusEvent::LaneEdited(_)
                | BusEvent::BackgroundTaskCompleted(_)
                | BusEvent::BackgroundTaskProgress(_)
                | BusEvent::BackgroundTaskStalled(_)
                | BusEvent::SwarmAwaitCompleted(_)
                | BusEvent::SwarmWorkerReported(_)
                | BusEvent::PeerMessageReceived(_)
                | BusEvent::ProviderTurnStarted(_)
                | BusEvent::UiActivity(_)
                | BusEvent::ToolUpdated(_)
                | BusEvent::SubagentStatus(_)
                | BusEvent::BatchProgress(_)
                | BusEvent::TodoUpdated(_)
                | BusEvent::SwarmOutputTail(_)
        ) {
            publication.retain(|sender| {
                // A publication racing an existing transfer cannot block its
                // synchronous producer. Queue it without admission instead:
                // dispatch waits for the fence and rechecks durable ownership.
                let activity = match event.runtime_session_id() {
                    Some(session) => crate::runtime_activity::global().try_enter_session(session),
                    None => crate::runtime_activity::global().try_enter_global(),
                }
                .ok()
                .map(Arc::new);
                self.runtime_epoch.fetch_add(1, Ordering::SeqCst);
                self.runtime_pending.fetch_add(1, Ordering::SeqCst);
                sender
                    .send(RuntimeBusDelivery {
                        event: event.clone(),
                        _pending: Arc::new(PendingRuntimeDelivery(self.runtime_pending.clone())),
                        _activity: activity,
                    })
                    .is_ok()
            });
        }
        if let BusEvent::UpdateStatus(status) = &event {
            let mut latest = latest_update_status()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *latest = Some(status.clone());
        }
        let _ = self.sender.send(event);
    }

    pub fn latest_update_status(&self) -> Option<UpdateStatus> {
        latest_update_status()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn publish_models_updated(&self) {
        // A models-updated publish means some provider catalog changed
        // out-of-band. Invalidate memoized route catalogs so the next render
        // rebuilds from the new cache instead of serving a stale memo.
        crate::provider::catalog_generation::bump_catalog_generation();

        let delay = {
            let now = Instant::now();
            let mut state = self
                .models_updated_state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match state.last_published_at {
                None => {
                    state.last_published_at = Some(now);
                    None
                }
                Some(last) => {
                    let elapsed = now.saturating_duration_since(last);
                    if elapsed >= MODELS_UPDATED_DEBOUNCE {
                        state.last_published_at = Some(now);
                        None
                    } else if state.publish_pending {
                        return;
                    } else {
                        state.publish_pending = true;
                        Some(MODELS_UPDATED_DEBOUNCE - elapsed)
                    }
                }
            }
        };

        if let Some(delay) = delay {
            let Ok(handle) = tokio::runtime::Handle::try_current() else {
                let mut state = self
                    .models_updated_state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.publish_pending = false;
                state.last_published_at = Some(Instant::now());
                drop(state);
                self.publish(BusEvent::ModelsUpdated);
                return;
            };
            // The delayed publish must flow through *this* bus instance (its
            // sender and its debounce state), not Bus::global(): an isolated
            // test bus would otherwise leak its coalesced event onto the
            // global bus and clear the wrong pending flag.
            let state = std::sync::Arc::clone(&self.models_updated_state);
            let sender = self.sender.clone();
            handle.spawn(async move {
                tokio::time::sleep(delay).await;
                let mut state = state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.publish_pending = false;
                state.last_published_at = Some(Instant::now());
                drop(state);
                if sender.send(BusEvent::ModelsUpdated).is_err() {
                    crate::logging::debug("Model update notification has no subscribers");
                }
            });
            return;
        }

        self.publish(BusEvent::ModelsUpdated);
    }
}

#[cfg(test)]
mod tests;
