// Purpose: Turn relay items into a provider event stream with a confirmed serving account and model.
// Invariants: A handoff, retry or newer call clears earlier identity. Worker turns accept only local usage and routes.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay/progress.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// ├── external: async_stream [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_stream [runtime]
use super::ServerlessGatewayProvider;
use super::inference::{LocalResponse, WorkerRoute};
use crate::message::StreamEvent;
#[cfg(test)]
use jcode_serverless::gateway::LiveTurnProgress;
use jcode_serverless::gateway::ResponseUsage;
use tokio::sync::{mpsc, oneshot, watch};

mod progress;
pub(super) use progress::{LiveRelay, Progress, ProgressOffset, ProgressSender, progress_channel};

#[cfg(test)]
#[path = "live_relay_tests.rs"]
mod tests;

/// Ordered local controls, not provider events. A handoff or new worker RPC
/// can invalidate display observations without rolling back committed output.
#[derive(Debug)]
pub(super) enum RelayItem {
    Event(anyhow::Result<StreamEvent>),
    Reset,
    Terminal { account: bool, model: bool },
}

#[derive(Default)]
pub(super) struct ServingState {
    pub account: Option<String>,
    pub model: Option<String>,
    pub auth_method: Option<jcode_provider_core::ServingAuth>,
    pub started: bool,
    // A route change (including away and back) or another call in this same
    // session invalidates queued receipts without changing the worker.
    epoch: u64,
}

impl ServingState {
    fn begin_call(&mut self) -> u64 {
        self.reset();
        self.started = true;
        self.epoch
    }

    pub(super) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.started = false;
        self.clear_identity();
    }

    fn clear_identity(&mut self) {
        self.model = None;
        self.auth_method = None;
        self.account = None;
    }
}

impl ServerlessGatewayProvider {
    pub(super) fn lock_serving(&self) -> std::sync::MutexGuard<'_, ServingState> {
        self.serving.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Both progress and the terminal receipt carry the same ordered identity.
/// An account switch invalidates its previous model before the new one arrives.
pub(super) fn identity_events(
    account: Option<String>,
    model: Option<String>,
) -> impl Iterator<Item = StreamEvent> {
    account
        .map(|account_key| StreamEvent::ServingAccount { account_key })
        .into_iter()
        .chain(model.map(|model| StreamEvent::ResolvedModel { model }))
}

pub(super) fn served_oauth_label(account_key: &str) -> Option<String> {
    let (family, _) = account_key.split_once(':')?;
    if !matches!(family, "openai" | "claude") {
        return None;
    }
    let method = ServerlessGatewayProvider::pool_key_to_api_method(account_key);
    jcode_provider_core::oauth_account_label(&method).map(str::to_owned)
}

fn valid_account(family: &str, account_key: &str) -> bool {
    jcode_serverless::gateway::account_oauth_mode(family, account_key).is_ok()
        && (!account_key.contains(':') || served_oauth_label(account_key).is_some())
}

fn valid_model(family: &str, model: &str) -> bool {
    jcode_serverless::gateway::valid_served_model(model)
        && super::exact_route::compatible(family, None, model)
}

pub(super) async fn finish(
    tx: &mpsc::Sender<RelayItem>,
    reply: super::handoff::FinishedTurn,
    family: &str,
    streamed: &std::sync::Mutex<LiveRelay>,
    binding: Option<(
        super::inference::Binding,
        oneshot::Sender<Option<LocalResponse>>,
    )>,
) {
    let usage = if let Some((binding, measured)) = binding {
        if measured.send(binding.take_response()).is_err() {
            return;
        }
        None
    } else {
        let usage = reply.native_usage(family);
        let terminal = RelayItem::Terminal {
            account: reply
                .served_account
                .as_deref()
                .is_some_and(|key| valid_account(family, key)),
            model: reply
                .served_model
                .as_deref()
                .is_some_and(|m| valid_model(family, m)),
        };
        if tx.send(terminal).await.is_err() {
            return;
        }
        for event in identity_events(reply.served_account, reply.served_model) {
            if tx.send(RelayItem::Event(Ok(event))).await.is_err() {
                return;
            }
        }
        usage
    };
    let rest = streamed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .final_rest(reply.response);
    for event in (!rest.is_empty())
        .then_some(StreamEvent::TextDelta(rest))
        .into_iter()
        .chain(usage_events(usage))
        .chain([StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        }])
    {
        if tx.send(RelayItem::Event(Ok(event))).await.is_err() {
            crate::logging::debug("Remote turn consumer disconnected before terminal publication");
            return;
        }
    }
}

/// Only observations from the successful terminal can become TokenUsage.
/// Keep absent fields absent, even if the live preview had both counters.
fn usage_events(usage: Option<ResponseUsage>) -> impl Iterator<Item = StreamEvent> {
    usage.filter(|u| !u.is_empty()).into_iter().flat_map(|u| {
        u.input_includes_cache
            .map(StreamEvent::InputIncludesCache)
            .into_iter()
            .chain([StreamEvent::TokenUsage {
                input_tokens: u.input_tokens,
                output_tokens: u.output_tokens,
                cache_read_input_tokens: u.cache_read_input_tokens,
                cache_creation_input_tokens: u.cache_creation_input_tokens,
            }])
    })
}

/// Only local model observations may enter a delegated turn. Drop both live
/// and terminal gateway identity claims before merging the two sources.
pub(super) fn worker_stream(
    provider: &ServerlessGatewayProvider,
    mut rx: mpsc::Receiver<RelayItem>,
) -> (
    crate::provider::EventStream,
    watch::Sender<WorkerRoute>,
    oneshot::Sender<Option<LocalResponse>>,
) {
    use RelayItem::Event;
    let (usage_tx, mut usage_rx) = oneshot::channel::<Option<LocalResponse>>();
    let (tx, mut routes) = watch::channel(WorkerRoute::default());
    let events = async_stream::stream! {
        let mut last = WorkerRoute::default();
        loop {
            let event = tokio::select! {
                biased;
                Ok(()) = routes.changed() => {
                    let route = routes.borrow_and_update().clone();
                    let new_call = route.call != last.call;
                    if new_call || (last.accepted.is_some() && route.accepted.is_none()) {
                        yield RelayItem::Reset;
                    }
                    if (new_call || route.accepted != last.accepted)
                        && let Some((model, auth_method)) = route.accepted.clone() {
                        yield Event(Ok(StreamEvent::ServingRoute { model, auth_method }));
                    }
                    if (new_call || route.resolved != last.resolved)
                        && let Some(model) = route.resolved.clone() {
                        yield Event(Ok(StreamEvent::ResolvedModel { model }));
                    }
                    if (new_call || route.upstream != last.upstream)
                        && let Some(provider) = route.upstream.clone() {
                        yield Event(Ok(StreamEvent::UpstreamProvider { provider }));
                    }
                    last = route;
                    continue;
                }
                event = rx.recv() => match event {
                    Some(Event(Ok(StreamEvent::ResolvedModel { .. } | StreamEvent::ServingAccount { .. }
                        | StreamEvent::UpstreamProvider { .. } | StreamEvent::ServingRoute { .. }
                        | StreamEvent::InputIncludesCache(_) | StreamEvent::TokenUsage { .. }
                        | StreamEvent::MeteredCost(_)))) | Some(RelayItem::Terminal { .. }) => {
                        continue;
                    }
                    Some(event) => event,
                    None => break,
                },
            };
            if matches!(event, RelayItem::Reset | Event(Ok(StreamEvent::RetryRollback { .. }))) {
                // The watch can overtake a delayed rollback on the gateway
                // stream. Reapply the current local route after that barrier.
                last = WorkerRoute::default();
                routes.mark_changed();
            }
            if matches!(event, Event(Ok(StreamEvent::MessageEnd { .. }))) {
                // Sent before MessageEnd on a separate in-process path. Never
                // wait on a worker after the turn or accept a gateway claim.
                if let Ok(Some(response)) = usage_rx.try_recv() {
                    for nanos in response.receipts {
                        yield Event(Ok(StreamEvent::MeteredCost(nanos)));
                    }
                    for measured in usage_events(Some(response.counters)) {
                        yield Event(Ok(measured));
                    }
                }
            }
            yield event;
        }
    };
    (serving_events(provider, None, events), tx, usage_tx)
}

pub(super) fn serving_stream(
    provider: &ServerlessGatewayProvider,
    family: &str,
    rx: mpsc::Receiver<RelayItem>,
) -> crate::provider::EventStream {
    serving_events(
        provider,
        Some(family),
        tokio_stream::wrappers::ReceiverStream::new(rx),
    )
}

fn serving_events(
    provider: &ServerlessGatewayProvider,
    gateway_family: Option<&str>,
    events: impl futures::Stream<Item = RelayItem> + Send + 'static,
) -> crate::provider::EventStream {
    use tokio_stream::StreamExt;
    let local = gateway_family.is_none() && provider.inference.is_some();
    let family = gateway_family.unwrap_or("").to_owned();
    let slot = provider.serving.clone();
    let execution = provider.execution.clone();
    let generation = execution.generation();
    let epoch = provider.lock_serving().begin_call();
    let byok = provider.inference.is_none() && matches!(family.as_str(), "openai" | "anthropic");
    let mut confirmed_account = false;
    let mut confirmed_model = false;
    Box::pin(
        // Apply identity at consumption, not in the producer task: a queued later
        // switch (including the terminal receipt) must not overtake an earlier one.
        events.filter_map(move |item| {
            let current = || {
                let state = slot.lock().unwrap_or_else(|e| e.into_inner());
                (state.epoch == epoch && execution.generation() == generation).then_some(state)
            };
            let item = match item {
                RelayItem::Event(event) => event,
                RelayItem::Reset => {
                    current()?.clear_identity();
                    confirmed_model = false;
                    confirmed_account = false;
                    return None;
                }
                RelayItem::Terminal { account, model } => {
                    // A missing terminal field is not a continuation of a
                    // progress observation, even when the model is unchanged.
                    let mut state = current()?;
                    if !account {
                        confirmed_model &= !confirmed_account;
                        confirmed_account = false;
                        state.account = None;
                    }
                    if !model {
                        confirmed_model = false;
                        state.model = None;
                    }
                    return None;
                }
            };
            match &item {
                Ok(StreamEvent::RetryRollback { .. }) => {
                    current()?.clear_identity();
                    confirmed_model = false;
                    confirmed_account = false;
                }
                Ok(StreamEvent::ServingRoute { model, auth_method }) if local => {
                    let mut state = current()?;
                    state.model = Some(model.clone());
                    state.auth_method = Some(*auth_method);
                    confirmed_model = false;
                }
                Ok(StreamEvent::UpstreamProvider { .. }) if local => drop(current()?),
                Ok(StreamEvent::MeteredCost(_)) if !local => return None,
                Ok(
                    StreamEvent::InputIncludesCache(_)
                    | StreamEvent::TokenUsage { .. }
                    | StreamEvent::MeteredCost(_),
                ) => drop(current()?),
                Ok(StreamEvent::ServingAccount { account_key }) => {
                    if !byok || !valid_account(&family, account_key) {
                        return None;
                    }
                    let mut state = current()?;
                    if confirmed_account && state.account.as_ref() == Some(account_key) {
                        return None;
                    }
                    if state.account.as_ref() != Some(account_key) {
                        state.model = None;
                    }
                    state.account = Some(account_key.clone());
                    confirmed_account = true;
                }
                Ok(StreamEvent::ResolvedModel { model }) => {
                    if !(local && jcode_serverless::gateway::valid_served_model(model)
                        || byok && valid_model(&family, model))
                    {
                        return None;
                    }
                    let mut state = current()?;
                    if confirmed_model && state.model.as_ref() == Some(model) {
                        return None;
                    }
                    if !confirmed_account {
                        // Do not associate a model-only receipt with an old
                        // turn's credential while waiting for MessageEnd.
                        state.account = None;
                    }
                    state.model = Some(model.clone());
                    confirmed_model = true;
                }
                Ok(StreamEvent::MessageEnd { .. }) if byok && !confirmed_account => {
                    // A legacy vault may return a model without an account.
                    if let Some(mut state) = current() {
                        state.account = None;
                    }
                }
                _ => {}
            }
            Some(item)
        }),
    )
}
