// Purpose: Start account-bound browser login and offer device authorization when automatic callback capture is unavailable.
// Invariants: Share one attempt across callback paths and keep manual paste available if device authorization fails.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-terminal-prompt/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── external: base64 [runtime]
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: rand [runtime]
// ├── external: sha2 [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
use super::*;

impl App {
    pub(super) fn start_openai_login(&mut self) {
        let label = crate::auth::codex::login_target_label(None)
            .unwrap_or_else(|_| crate::auth::codex::primary_account_label());
        self.start_openai_login_for_account(&label);
    }

    pub(in crate::tui::app) fn start_openai_login_for_account(&mut self, label: &str) {
        self.start_openai_login_for_account_mode(label, false);
    }

    pub(in crate::tui::app) fn start_openai_login_for_account_mode(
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
        let target_snapshot = match Self::saved_login_snapshot("openai", label) {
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

        let state: String = {
            let bytes: [u8; 16] = rand::random();
            hex::encode(bytes)
        };

        let port = crate::auth::oauth::openai::DEFAULT_PORT;
        let redirect_uri = crate::auth::oauth::openai::redirect_uri(port);
        let auth_url = crate::auth::oauth::openai_auth_url_with_prompt(
            &redirect_uri,
            &challenge,
            &state,
            Some("login"),
        );
        let qr_section = jcode_terminal_prompt::qr::markdown_section_for_tui(
            &auth_url,
            "Scan this on another device if this machine has no browser, then paste the full callback URL here:",
        )
        .map(|section| format!("\n\n{section}"))
        .unwrap_or_default();

        let callback_listener = crate::auth::oauth::bind_callback_listener(port).ok();
        let callback_available = callback_listener.is_some();
        let browser_opened = Self::open_auth_browser(&auth_url);
        let label_owned = label.to_string();
        let attempt = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let completion = self.saved_login_completion(
            "openai",
            label,
            &verifier,
            target_snapshot.1.clone(),
            replace,
            attempt.clone(),
        );

        if let Some(listener) = callback_listener {
            let verifier_clone = verifier.clone();
            let state_clone = state.clone();
            let label_clone = label_owned.clone();
            let callback_snapshot = target_snapshot.clone();
            let mut completion = completion.clone();
            tokio::spawn(async move {
                if let Some(result) = Self::openai_login_callback(
                    verifier_clone,
                    state_clone,
                    Some(label_clone),
                    listener,
                    callback_snapshot,
                    &mut completion,
                )
                .await
                {
                    Self::publish_saved_login_completion(completion, result);
                }
            });
        }

        let callback_line = if callback_available {
            format!(
                "Waiting for callback on localhost:{}... (this will complete automatically)\n",
                port
            )
        } else {
            format!(
                "Local callback port localhost:{} is unavailable, so finish in any browser and paste the full callback URL here.\n",
                port
            )
        };
        let preflight = Self::record_oauth_preflight(
            "openai",
            browser_opened,
            Some(&format!("localhost:{}", port)),
            Some(callback_available),
        );

        let device_fallback_cancelled = if !browser_opened || !callback_available {
            let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            Self::spawn_openai_device_fallback(
                label_owned.clone(),
                target_snapshot.clone(),
                completion.clone(),
                std::sync::Arc::clone(&cancelled),
            );
            Some(cancelled)
        } else {
            None
        };

        self.show_openai_login_progress(
            label,
            &auth_url,
            browser_opened,
            callback_available,
            &format!("{preflight}\n{callback_line}\nIf Continue is disabled, wait for the page to finish loading.\nPaste the full callback URL or query string to finish from another device.{qr_section}"),
        );
        self.set_status_notice(format!("Login [{}]: waiting...", label));
        self.begin_pending_login(PendingLogin::OpenAiAccount {
            verifier,
            expected_existing: target_snapshot.0,
            expected_identity: target_snapshot.1,
            replace,
            attempt: attempt.clone(),
            label: label.to_string(),
            expected_state: state,
            redirect_uri,
            device_fallback_cancelled,
        });
    }

    /// Automatically try OpenAI's device-code flow when browser launch or the
    /// localhost:1455 callback listener is unavailable (e.g. headless/SSH/busy port).
    /// If device-code auth is unavailable or disabled on the account, stays silent
    /// so the already-displayed manual callback URL card remains active.
    fn spawn_openai_device_fallback(
        label: String,
        target_snapshot: (bool, Option<String>),
        mut completion: crate::bus::SavedAccountLoginCompleted,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        handle.spawn(async move {
            use std::sync::atomic::Ordering;

            let device = match crate::auth::oauth::start_openai_device_login().await {
                Ok(device) => device,
                Err(err) => {
                    crate::logging::info(&format!(
                        "OpenAI device-code fallback unavailable (keeping manual callback): {}",
                        err
                    ));
                    return;
                }
            };
            if cancelled.load(Ordering::Acquire)
                || completion.attempt.load(Ordering::Acquire) != 0
            {
                return;
            }
            let clipboard_ok = super::helpers::copy_to_clipboard(&device.user_code);
            let qr_section = jcode_terminal_prompt::qr::markdown_section_for_tui(
                &device.verification_url,
                "Scan this on a phone or another device to enter the code:",
            )
            .map(|section| format!("\n\n{section}"))
            .unwrap_or_default();
            let details = format!(
                "Open {} on any browser or phone and enter code `{}`.\nYou can still paste a manual OAuth callback URL here if preferred.{qr_section}",
                device.verification_url, device.user_code
            );
            let card = auth_progress::encode_device_login_card(
                "OpenAI",
                &device.verification_url,
                Some(&device.user_code),
                clipboard_ok,
                false,
                "Waiting for OpenAI approval (or paste callback URL)",
                "Paste callback URL here if needed · /cancel",
                &details,
            );
            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                provider: format!("openai_device_code#{}", completion.request_id),
                success: true,
                message: card,
            }));

            let interval = std::time::Duration::from_secs(device.interval.max(1));
            loop {
                if cancelled.load(Ordering::Acquire)
                || completion.attempt.load(Ordering::Acquire) != 0
            {
                    return;
                }
                match crate::auth::oauth::poll_openai_device_login_at(
                    crate::auth::oauth::openai::AUTH_BASE,
                    &device.device_auth_id,
                    &device.user_code,
                )
                .await
                {
                    Ok(Some((code, verifier))) => {
                        if cancelled.load(Ordering::Acquire)
                || completion.attempt.load(Ordering::Acquire) != 0
            {
                            return;
                        }
                        let result = Self::openai_token_exchange(
                            verifier,
                            code,
                            Some(label),
                            None,
                            crate::auth::oauth::openai::DEVICE_REDIRECT_URI,
                            target_snapshot,
                            &mut completion,
                        )
                        .await;
                        Self::publish_saved_login_completion(completion, result);
                        return;
                    }
                    Ok(None) => {
                        if chrono::Utc::now().timestamp_millis() >= device.expires_at_ms {
                            crate::logging::info("OpenAI device-code fallback expired.");
                            return;
                        }
                        tokio::time::sleep(interval).await;
                    }
                    Err(err) => {
                        crate::logging::info(&format!(
                            "OpenAI device-code polling stopped: {}",
                            err
                        ));
                        return;
                    }
                }
            }
        });
    }
}
