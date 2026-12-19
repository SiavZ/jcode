// Purpose: Schedule post-login and stale native model catalog prefetches and track outstanding work.
// Invariants: Check runtime availability and freshness first and release the pending counter on task exit.
// Outbound module/file tree:
// crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/startup.rs
// └── crates/jcode-base/src/provider/startup/bootstrap.rs
use super::*;

impl MultiProvider {
    pub(in crate::provider) fn spawn_post_auth_model_refresh(
        &self,
        provider: Arc<dyn Provider>,
        provider_label: &'static str,
    ) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            crate::logging::auth_event(
                "post_auth_model_refresh_skipped",
                provider_label,
                &[("reason", "no_tokio_runtime")],
            );
            return;
        };

        self.post_auth_refreshes_pending
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let pending = Arc::clone(&self.post_auth_refreshes_pending);

        handle.spawn(async move {
            struct PendingGuard(Arc<std::sync::atomic::AtomicUsize>);
            impl Drop for PendingGuard {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                }
            }
            let _pending_guard = PendingGuard(pending);
            let refresh_started = std::time::Instant::now();
            crate::logging::auth_event("post_auth_model_refresh_started", provider_label, &[]);
            provider.invalidate_credentials().await;
            match provider.prefetch_models().await {
                Ok(()) => {
                    let duration_ms = refresh_started.elapsed().as_millis().to_string();
                    crate::logging::auth_event(
                        "post_auth_model_refresh_completed",
                        provider_label,
                        &[("duration_ms", duration_ms.as_str())],
                    );
                    crate::bus::Bus::global().publish_models_updated();
                }
                Err(err) => {
                    let reason = err.to_string();
                    let duration_ms = refresh_started.elapsed().as_millis().to_string();
                    crate::logging::auth_event(
                        "post_auth_model_refresh_failed",
                        provider_label,
                        &[
                            ("reason", reason.as_str()),
                            ("duration_ms", duration_ms.as_str()),
                        ],
                    );
                    crate::logging::info(&format!(
                        "Failed to refresh {} models after auth change: {}",
                        provider_label, err
                    ));
                }
            }
        });
    }

    pub(in crate::provider) fn spawn_openai_catalog_refresh_if_needed(&self) {
        let Some(provider) = self.openai_provider() else {
            return;
        };
        if !begin_openai_model_catalog_refresh() {
            return;
        }

        tokio::spawn(async move {
            if let Err(err) = provider.prefetch_models().await {
                crate::logging::info(&format!(
                    "Failed to refresh OpenAI model catalog from provider bootstrap: {}",
                    err
                ));
            }
            finish_openai_model_catalog_refresh();
        });
    }

    pub(in crate::provider) fn spawn_anthropic_catalog_refresh_if_needed(&self) {
        let api_stale = anthropic::load_anthropic_api_key().is_ok()
            && should_refresh_anthropic_model_catalog_for_scope(
                &anthropic_catalog_scope_for_route(false),
            );
        let oauth_stale = auth::claude::load_credentials().is_ok()
            && should_refresh_anthropic_model_catalog_for_scope(
                &anthropic_catalog_scope_for_route(true),
            );
        if !api_stale && !oauth_stale {
            return;
        }
        let Some(provider) = self.anthropic_provider() else {
            return;
        };
        // The direct runtime multiplexes API key and OAuth. Its prefetch owns
        // independent scoped refresh guards, including when invoked elsewhere.
        tokio::spawn(async move {
            if let Err(err) = provider.prefetch_models().await {
                crate::logging::info(&format!(
                    "Failed to refresh Anthropic model catalogs: {err}"
                ));
            }
        });
    }
}
