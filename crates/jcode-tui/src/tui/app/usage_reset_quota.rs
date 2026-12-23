// Purpose: Recognize hard OpenAI quota failures and refresh the selected subscription snapshot.
// Invariants: Exclude transient throttling and invalidate only an unambiguous local login.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_tests.rs
// └── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
use super::*;

pub(super) fn is_hard_openai_quota_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "usage_limit_reached",
        "insufficient_quota",
        "usage limit has been reached",
        "usage limit reached",
        "you have hit your usage limit",
        "you've hit your usage limit",
        "you’ve hit your usage limit",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

impl App {
    pub(in crate::tui::app) fn refresh_openai_usage_after_quota_error(&mut self, error: &str) {
        if !is_hard_openai_quota_error(error)
            || self.info_widget_data().auth_method
                != crate::tui::info_widget::AuthMethod::OpenAIOAuth
        {
            return;
        }
        self.usage_reset.openai_quota_rejected = true;
        if crate::tui::is_ssh_remote() || self.usage_reset.quota_refresh.is_some() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let account = self.window_account_label("openai");
        let email = self.openai_widget_account_email();
        let (sender, receiver) = oneshot::channel();
        self.usage_reset.quota_refresh = Some(receiver);
        runtime.spawn(async move {
            // Refresh only a uniquely identified session account. The global
            // active login may belong to an entirely different session.
            if let Some(account) = account {
                crate::usage::invalidate_openai_usage_cache(Some(&account)).await;
            } else if let Some(email) = email {
                let accounts = crate::auth::codex::list_accounts().unwrap_or_default();
                let mut matches = accounts.iter().filter(|account| {
                    account.email.as_deref().is_some_and(|candidate| {
                        candidate.trim().eq_ignore_ascii_case(email.trim())
                    })
                });
                if let Some(account) = matches.next()
                    && matches.next().is_none()
                {
                    // Quota snapshots only, never provider cooldowns.
                    crate::usage::invalidate_openai_usage_cache(Some(&account.label)).await;
                }
            }
            let _ = sender.send(());
        });
    }
}
