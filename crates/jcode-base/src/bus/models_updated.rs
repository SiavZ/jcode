// Purpose: Publish model catalog changes and merge bursts of them into one delayed event per bus.
// Invariants: Invalidate cached route catalogs on every call. A delayed event uses the sender and state of its own bus, never the global bus.
// Outbound module/file tree:
// crates/jcode-base/src/bus/models_updated.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/catalog_generation.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::{Bus, BusEvent};
use std::time::{Duration, Instant};

const MODELS_UPDATED_DEBOUNCE: Duration = Duration::from_millis(750);

#[derive(Default)]
pub(super) struct ModelsUpdatedPublishState {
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
