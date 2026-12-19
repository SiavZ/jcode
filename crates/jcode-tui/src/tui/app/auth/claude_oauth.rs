// Purpose: Offer Claude Code or browser login and start OAuth for the chosen saved label.
// Invariants: Capture the identity snapshot before exchange and share the attempt guard across automatic and pasted callbacks.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-terminal-prompt/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── external: base64 [runtime]
// ├── external: rand [runtime]
// ├── external: sha2 [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// └── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn start_claude_login(&mut self) {
        let prompt = if crate::auth::claude::prefer_claude_code_cli_login() {
            "Claude login method\n\n1. Jcode OAuth: sign in directly in a browser.\n2. Claude Code CLI (default): sign in with `claude auth login` in a new terminal, then approve Jcode's access to that login.\n\nReply 1 or 2 (Enter for 2), or /cancel."
        } else {
            "Claude login method\n\n1. Jcode OAuth (default): sign in directly in a browser.\n2. Claude Code CLI: sign in with `claude auth login` in a new terminal, then approve Jcode's access to that login.\n\nReply 1 or 2 (Enter for 1), or /cancel."
        };
        self.push_display_message(DisplayMessage::system(prompt.to_string()));
        self.set_status_notice("Claude login: choose 1 or 2");
        self.begin_pending_login(PendingLogin::ClaudeMethodChoice);
    }

    pub(super) fn start_jcode_claude_login(&mut self) {
        let label = crate::auth::claude::login_target_label(None)
            .unwrap_or_else(|_| crate::auth::claude::primary_account_label());
        self.start_claude_login_for_account(&label);
    }

    pub(in crate::tui::app) fn start_claude_login_for_account(&mut self, label: &str) {
        self.start_claude_login_for_account_mode(label, false);
    }

    pub(in crate::tui::app) fn start_claude_login_for_account_mode(
        &mut self,
        label: &str,
        replace: bool,
    ) {
        if let Some(previous) = self.pending_login.take()
            && !previous.cancel_saved_attempt()
        {
            self.pending_login = Some(previous);
            self.set_status_notice("Login is already saving; waiting for completion");
            return;
        }
        let target_snapshot = match Self::saved_login_snapshot("claude", label) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.push_display_message(DisplayMessage::error(error));
                return;
            }
        };
        if replace && !target_snapshot.0 {
            self.push_display_message(DisplayMessage::error(
                "The saved login was removed. No credentials were replaced.".to_string(),
            ));
            return;
        }
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};

        let verifier: String = {
            use rand::Rng;
            const CHARSET: &[u8] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
            let mut rng = rand::rng();
            (0..64)
                .map(|_| {
                    let idx = rng.random_range(0..CHARSET.len());
                    CHARSET[idx] as char
                })
                .collect()
        };

        let mut hasher = Sha256::new();
        hasher.update(verifier.as_bytes());
        let hash = hasher.finalize();
        let challenge = URL_SAFE_NO_PAD.encode(hash);

        // Try a loopback callback first so the user never has to copy/paste the
        // authorization code (mirrors the OpenAI/Gemini flows). Claude uses the
        // PKCE verifier as the OAuth `state`, so we wait for that on the
        // listener. If binding fails we fall back to manual paste with the
        // hosted redirect page.
        let callback_listener = crate::auth::oauth::bind_callback_listener(0).ok();
        let callback_port = callback_listener
            .as_ref()
            .and_then(|l| l.local_addr().ok())
            .map(|addr| addr.port());
        let callback_available = callback_listener.is_some() && callback_port.is_some();

        let (auth_url, redirect_uri) = match callback_port {
            Some(port) if callback_available => {
                let redirect_uri = format!("http://localhost:{}/callback", port);
                let auth_url =
                    crate::auth::oauth::claude_auth_url(&redirect_uri, &challenge, &verifier);
                (auth_url, redirect_uri)
            }
            _ => {
                let redirect_uri = crate::auth::oauth::claude::REDIRECT_URI.to_string();
                let auth_url =
                    crate::auth::oauth::claude_auth_url(&redirect_uri, &challenge, &verifier);
                (auth_url, redirect_uri)
            }
        };
        let qr_section = jcode_terminal_prompt::qr::markdown_section_for_tui(
            &auth_url,
            "Scan this on another device if this machine has no browser:",
        )
        .map(|section| format!("\n\n{section}"))
        .unwrap_or_default();

        let browser_opened = Self::open_auth_browser(&auth_url);
        let preflight = Self::record_oauth_preflight(
            "claude",
            browser_opened,
            callback_port.map(|p| format!("localhost:{}", p)).as_deref(),
            Some(callback_available),
        );

        let attempt = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let completion = self.saved_login_completion(
            "claude",
            label,
            &verifier,
            target_snapshot.1.clone(),
            replace,
            attempt.clone(),
        );
        // Both callback paths share one cancellation/commit guard.
        if let (Some(listener), true) = (callback_listener, callback_available) {
            let verifier_clone = verifier.clone();
            let label_clone = label.to_string();
            let redirect_clone = redirect_uri.clone();
            let callback_snapshot = target_snapshot.clone();
            let mut completion = completion.clone();
            tokio::spawn(async move {
                let result = Self::claude_login_callback(
                    verifier_clone,
                    label_clone,
                    redirect_clone,
                    listener,
                    callback_snapshot,
                    &mut completion,
                )
                .await;
                Self::publish_saved_login_completion(completion, result);
            });
        }

        let callback_line = if callback_available {
            "Waiting for the browser callback... (this completes automatically)\n".to_string()
        } else {
            "After logging in, copy the callback URL or authorization code and paste it here.\n"
                .to_string()
        };
        let details = format!(
            "{}{}{}{}",
            if preflight.is_empty() {
                String::new()
            } else {
                format!("{preflight}\n")
            },
            callback_line,
            if preflight.is_empty() {
                String::new()
            } else {
                "Manual-safe fallback is already active here.\n".to_string()
            },
            qr_section.trim_start_matches('\n')
        );

        self.show_oauth_login_progress(
            auth_progress::CLAUDE_LOGIN_TITLE,
            "Claude",
            Some(label),
            &auth_url,
            browser_opened,
            callback_available,
            "Paste callback URL or code here if needed",
            &details,
        );
        if callback_available {
            self.set_status_notice(format!("Login [{}]: waiting...", label));
        } else {
            self.set_status_notice(format!("Login [{}]: paste code...", label));
        }
        self.begin_pending_login(PendingLogin::ClaudeAccount {
            verifier,
            expected_existing: target_snapshot.0,
            expected_identity: target_snapshot.1,
            replace,
            attempt: attempt.clone(),
            label: label.to_string(),
            redirect_uri: if callback_available {
                Some(redirect_uri)
            } else {
                None
            },
        });
    }
}
