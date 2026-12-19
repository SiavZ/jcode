// Purpose: Request and poll the Grok Build device grant and publish browser instructions.
// Invariants: Keep authorization progress distinct from final login success or failure.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-terminal-prompt/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// └── crates/jcode-tui/src/tui/app/auth/providers.rs
use super::*;

impl App {
    pub(super) fn start_grok_build_login(&mut self) {
        self.set_status_notice("Grok Build: preparing sign-in...");
        self.begin_pending_login(PendingLogin::GrokBuild);
        self.upsert_login_progress_card(
            auth_progress::GROK_BUILD_LOGIN_TITLE,
            "Grok Build login: requesting xAI device code...\nType /cancel to abort.".to_string(),
        );

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                provider: "grok-build".to_string(),
                success: false,
                message: "Grok Build login requires the async runtime.".to_string(),
            }));
            return;
        };
        handle.spawn(async move {
            let client = crate::provider::shared_http_client();
            let authorization = match crate::auth::grok_build::initiate_device_login(&client).await {
                Ok(authorization) => authorization,
                Err(error) => {
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: "grok-build".to_string(),
                        success: false,
                        message: format!("Failed to start Grok Build login: {error:#}"),
                    }));
                    return;
                }
            };
            let url = authorization
                .verification_uri_complete
                .as_deref()
                .unwrap_or(&authorization.verification_uri);
            let clipboard_ok = super::helpers::copy_to_clipboard(&authorization.user_code);
            let browser_opened = Self::open_auth_browser(url);
            let qr_section = jcode_terminal_prompt::qr::markdown_section_for_tui(
                url,
                "Scan this on another device to open the xAI verification page:",
            )
            .map(|section| format!("\n\n{section}"))
            .unwrap_or_default();
            let details = format!(
                "Confirm code `{}` in your browser. You do not need to install the Grok CLI.{qr_section}",
                authorization.user_code
            );
            let card = auth_progress::encode_device_login_card(
                "xAI",
                url,
                Some(&authorization.user_code),
                clipboard_ok,
                browser_opened,
                "Waiting for xAI browser approval",
                "Type /cancel to abort",
                &details,
            );
            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                provider: "grok_build_code".to_string(),
                success: true,
                message: card,
            }));

            match crate::auth::grok_build::complete_device_login(&client, &authorization).await {
                Ok(()) => {
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: "grok-build".to_string(),
                        success: true,
                        message: "Grok Build login complete. Jcode is refreshing the provider and model list."
                            .to_string(),
                    }));
                }
                Err(error) => {
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: "grok-build".to_string(),
                        success: false,
                        message: format!("Grok Build login failed: {error}"),
                    }));
                }
            }
        });
    }
}
