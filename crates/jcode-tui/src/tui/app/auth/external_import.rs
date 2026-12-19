// Purpose: Parse the selected external login candidates and report the import outcome on the bus.
// Invariants: Keep invalid selections editable and treat an empty selection as a skip.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// └── crates/jcode-tui/src/tui/app/auth/login_input.rs
use super::*;

impl App {
    pub(super) fn submit_external_import(
        &mut self,
        input: &str,
        candidates: Vec<crate::external_auth::ExternalAuthReviewCandidate>,
    ) {
        let selected = match crate::external_auth::parse_external_auth_review_selection(
            input,
            candidates.len(),
        ) {
            Ok(selected) => selected,
            Err(err) => {
                self.push_display_message(DisplayMessage::error(err.to_string()));
                self.pending_login = Some(PendingLogin::AutoImportSelection { candidates });
                return;
            }
        };

        if selected.is_empty() {
            self.push_display_message(DisplayMessage::system(
                "Skipped external login import. Run `/login` anytime to choose a provider."
                    .to_string(),
            ));
            self.set_status_notice("Login: auto import skipped");
            return;
        }

        self.set_status_notice("Login: importing approved sources...");
        tokio::spawn(async move {
            match crate::external_auth::run_external_auth_auto_import_candidates(
                &candidates,
                &selected,
            )
            .await
            {
                Ok(outcome) => {
                    // Auto-import bypasses the manual `pending_login`
                    // telemetry path, so record `auth_success` for each
                    // imported provider to keep the activation funnel
                    // accurate.
                    for (provider, method) in &outcome.imported_auth_labels {
                        crate::telemetry::record_auth_success(provider, method);
                    }
                    let imported_provider = if outcome.imported > 0 {
                        crate::auth::lifecycle::preferred_frontier_auth_provider(
                            &crate::auth::AuthStatus::check_fast(),
                        )
                        .or_else(|| outcome.preferred_activation_provider())
                        .unwrap_or("auto-import")
                        .to_string()
                    } else {
                        "auto-import".to_string()
                    };
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: imported_provider,
                        success: outcome.imported > 0,
                        message: outcome.render_markdown(),
                    }));
                }
                Err(err) => {
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: "auto-import".to_string(),
                        success: false,
                        message: format!("Auto import failed: {}", err),
                    }));
                }
            }
        });
    }
}
