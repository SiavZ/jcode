// Purpose: Drive Jcode account authorization, management links, activation and logout.
// Invariants: Report remote revocation and local credential cleanup outcomes without exposing the saved key.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// └── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn start_jcode_login(&mut self) {
        self.upsert_login_progress_card(
            auth_progress::JCODE_LOGIN_TITLE,
            "Jcode login: requesting browser approval...".to_string(),
        );
        self.set_status_notice("Jcode account: requesting browser approval");
        let session_id = self.session.id.clone();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.push_display_message(DisplayMessage::error(
                "Jcode account login requires the async runtime.".to_string(),
            ));
            return;
        };
        handle.spawn(async move {
            use crate::subscription_api::{
                ActivationOutcome, PollingBackoff, TokenPollOutcome,
            };
            use std::time::Duration;

            let publish = |message: String, status: &'static str| {
                crate::bus::Bus::global().publish(crate::bus::BusEvent::UiActivity(
                    crate::bus::UiActivity::background(
                        Some(session_id.clone()),
                        message,
                        Some(status),
                    ),
                ));
            };
            let client = crate::provider::shared_http_client();
            let api_base = crate::subscription_api::configured_api_base();
            let device = match crate::subscription_api::request_device_authorization(
                &client,
                &api_base,
                None,
            )
            .await
            {
                Ok(device) => device,
                Err(error) => {
                    publish(
                        format!(
                            "Jcode Account Login\n\nCould not start browser approval: {}\n\nRetry /accounts jcode login. No credential was saved.",
                            error
                        ),
                        "Jcode account login failed",
                    );
                    return;
                }
            };

            let opened = App::open_auth_browser(&device.verification_uri_complete);
            let card = auth_progress::encode_device_login_card(
                "Jcode",
                &device.verification_uri_complete,
                None,
                false,
                opened,
                "Waiting for browser approval",
                "Approve the request in your browser",
                "No email or API key is requested in the terminal.",
            );
            crate::bus::Bus::global().publish(crate::bus::BusEvent::LoginCompleted(
                crate::bus::LoginCompleted {
                    provider: "jcode_code".to_string(),
                    success: true,
                    message: card,
                },
            ));

            let approved = {
                let deadline = tokio::time::Instant::now()
                    + Duration::from_secs(device.expires_in.max(device.interval));
                let mut backoff = PollingBackoff::new(Duration::from_secs(device.interval));
                loop {
                    let delay = backoff.delay();
                    if tokio::time::Instant::now() + delay >= deadline {
                        break Err("Browser approval timed out. No credential was saved.".to_string());
                    }
                    tokio::time::sleep(delay).await;
                    match crate::subscription_api::poll_device_token_once(
                        &client,
                        &api_base,
                        &device.device_code,
                    )
                    .await
                    {
                        Ok(TokenPollOutcome::Pending) => backoff.on_pending(),
                        Ok(TokenPollOutcome::SlowDown { retry_after }) => {
                            backoff.on_slow_down(retry_after)
                        }
                        Ok(TokenPollOutcome::Approved(key)) => break Ok(key),
                        Ok(TokenPollOutcome::Expired) => break Err(
                            "The browser approval expired or was already exchanged. Start a new login."
                                .to_string(),
                        ),
                        Ok(TokenPollOutcome::Denied) => break Err(
                            "Jcode account login was canceled or denied in the browser."
                                .to_string(),
                        ),
                        Err(error) if error.is_temporary() => backoff.on_offline_error(),
                        Err(error) => break Err(error.to_string()),
                    }
                }
            };
            let approved = match approved {
                Ok(approved) => approved,
                Err(error) => {
                    publish(
                        format!("Jcode Account Login\n\n{error}\n\nRetry /accounts jcode login."),
                        "Jcode account login stopped",
                    );
                    return;
                }
            };

            if let Err(error) = crate::subscription_catalog::persist_account_credentials(
                &approved.api_key,
                Some(&approved.account_id),
                Some(&approved.email),
                Some(&approved.tier),
            ) {
                publish(
                    format!("Jcode Account Login\n\nBrowser approval succeeded, but secure credential persistence failed: {error}"),
                    "Jcode account credential save failed",
                );
                return;
            }
            crate::auth::AuthStatus::invalidate_cache();
            publish(
                format!(
                    "Jcode Account Approved\n\nSigned in as {}. The API key is stored with owner-only permissions. Finish setting your monthly spending limit in the browser; Jcode is checking /v1/me...",
                    approved.email
                ),
                "Jcode account: waiting for spending limit",
            );

            match crate::subscription_api::poll_for_paid_activation(
                &client,
                &api_base,
                &approved.api_key,
                crate::subscription_api::ACTIVATION_TIMEOUT,
                Duration::from_secs(device.interval.max(2)),
            )
            .await
            {
                ActivationOutcome::Active(me) => {
                    let message = format!(
                        "Jcode Account Ready\n\nHosted models are enabled for {} with a ${:.2} monthly spending limit. Models are being refreshed automatically.\n\nUsage: /usage\nManage limit: /accounts jcode manage\nLogout: /accounts jcode logout",
                        me.email,
                        me.usage.budget_usd
                    );
                    publish(message.clone(), "Jcode hosted models ready");

                    // The device flow used to stop after saving the credential and
                    // publishing a status message. Unlike every other login flow it
                    // never told the App that authentication had completed, so the
                    // running provider retained its pre-login routes until the user
                    // manually ran /refresh-model-list. Route activation also powers
                    // model-switch availability checks, which made every newly shown
                    // hosted model appear unavailable in that stale runtime.
                    crate::bus::Bus::global().publish(
                        crate::bus::BusEvent::LoginCompleted(crate::bus::LoginCompleted {
                            provider: "jcode".to_string(),
                            success: true,
                            message,
                        }),
                    );
                }
                ActivationOutcome::Canceled(_) => publish(
                    "Jcode Account Login\n\nBilling setup was canceled. The valid account key remains saved, but hosted usage is not enabled.\n\nStatus: /usage\nManage limit: /accounts jcode manage\nLogout: /accounts jcode logout".to_string(),
                    "Jcode hosted billing not active",
                ),
                ActivationOutcome::TimedOut { last_error_was_offline } => publish(
                    format!(
                        "Jcode Account Login\n\nA spending limit was not confirmed before timeout{}. The valid account key remains saved.\n\nStatus: /usage\nManage limit: /accounts jcode manage\nLogout: /accounts jcode logout",
                        if last_error_was_offline { " because the API remained unreachable" } else { "" }
                    ),
                    "Jcode hosted billing setup pending",
                ),
                ActivationOutcome::Revoked | ActivationOutcome::Denied => {
                    let _ = crate::subscription_catalog::clear_account_credentials();
                    publish(
                        "Jcode Account Login\n\nThe issued key was revoked or denied during activation checks. Local credentials were cleared. Retry /accounts jcode login.".to_string(),
                        "Jcode account key rejected",
                    );
                }
            }
        });
    }

    pub(in crate::tui::app) fn open_jcode_account_management(&mut self) {
        let url = crate::subscription_catalog::JCODE_ACCOUNT_URL;
        let opened = Self::open_auth_browser(url);
        self.push_display_message(DisplayMessage::system(format!(
            "Jcode Account Management\n\n{}{}",
            url,
            if opened {
                "\n\nOpened in your browser."
            } else {
                "\n\nThe browser could not be opened automatically. Open the public URL above manually."
            }
        )));
        self.set_status_notice("Jcode account management");
    }

    pub(in crate::tui::app) fn start_jcode_account_logout(&mut self) {
        self.set_status_notice("Jcode account: logging out");
        let session_id = self.session.id.clone();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            let result = crate::subscription_catalog::clear_account_credentials();
            match result {
                Ok(()) => self.push_display_message(DisplayMessage::system(
                    "Jcode account credentials and cache were cleared locally. Remote revocation could not be attempted without the async runtime."
                        .to_string(),
                )),
                Err(error) => self.push_display_message(DisplayMessage::error(format!(
                    "Failed to clear local Jcode account credentials: {error}"
                ))),
            }
            return;
        };
        handle.spawn(async move {
            let api_key = crate::subscription_catalog::configured_api_key();
            let remote = if let Some(api_key) = api_key.as_deref() {
                crate::subscription_api::revoke_current_key(
                    &crate::provider::shared_http_client(),
                    &crate::subscription_api::configured_api_base(),
                    api_key,
                )
                .await
            } else {
                Ok(())
            };
            let local = crate::subscription_catalog::clear_account_credentials();
            crate::auth::AuthStatus::invalidate_cache();
            let message = match local {
                Err(error) => format!(
                    "Jcode Account Logout\n\nFailed to securely clear local credentials: {error}"
                ),
                Ok(()) => match (api_key.is_some(), remote) {
                    (false, _) => "Jcode Account Logout\n\nNo local credential was present. Local account cache is clear.".to_string(),
                    (true, Ok(())) => "Jcode Account Logout\n\nThe current key was revoked. Local credentials and account cache were securely cleared.".to_string(),
                    (true, Err(crate::subscription_api::AccountApiError::Unauthorized)) => "Jcode Account Logout\n\nThe key was already revoked. Local credentials and account cache were securely cleared.".to_string(),
                    (true, Err(crate::subscription_api::AccountApiError::Offline(_))) => "Jcode Account Logout\n\nLocal credentials and account cache were securely cleared. The API was offline, so remote revocation could not be confirmed.".to_string(),
                    (true, Err(error)) => format!("Jcode Account Logout\n\nLocal credentials and account cache were securely cleared. Remote revocation could not be confirmed: {error}"),
                },
            };
            crate::bus::Bus::global().publish(crate::bus::BusEvent::UiActivity(
                crate::bus::UiActivity::background(
                    Some(session_id),
                    message,
                    Some("Jcode account logout complete"),
                ),
            ));
        });
    }
}
