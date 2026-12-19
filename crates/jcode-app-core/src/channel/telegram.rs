// Purpose: Send notifications to a Telegram chat and long-poll updates to record permission replies or inject user messages into the ambient runner.
// Invariants: Only messages from the configured chat with nonempty text are handled, the update offset always advances, and poll errors back off ten seconds.
// Outbound module/file tree:
// crates/jcode-app-core/src/channel/telegram.rs
// ├── crates/jcode-app-core/src/channel.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-base/src/telegram.rs
// ├── crates/jcode-notify-email/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

// ---------------------------------------------------------------------------
// Telegram channel
// ---------------------------------------------------------------------------

pub struct TelegramChannel {
    token: String,
    chat_id: String,
    reply_enabled: bool,
    client: reqwest::Client,
}

impl TelegramChannel {
    pub fn new(token: String, chat_id: String, reply_enabled: bool) -> Self {
        Self {
            token,
            chat_id,
            reply_enabled,
            client: crate::provider::shared_http_client(),
        }
    }
}

#[async_trait]
impl MessageChannel for TelegramChannel {
    fn name(&self) -> &str {
        "telegram"
    }

    fn is_send_enabled(&self) -> bool {
        true
    }

    fn is_reply_enabled(&self) -> bool {
        self.reply_enabled
    }

    async fn send(&self, text: &str) -> anyhow::Result<()> {
        logging::debug(&format!(
            "sending telegram notification bytes={}",
            text.len()
        ));
        crate::telegram::send_message(&self.client, &self.token, &self.chat_id, text).await
    }

    async fn reply_loop(&self, runner: AmbientRunnerHandle) {
        let mut offset: Option<i64> = None;

        loop {
            match crate::telegram::get_updates(&self.client, &self.token, offset, 30).await {
                Ok(updates) => {
                    if !updates.is_empty() {
                        logging::debug(&format!(
                            "telegram reply loop received update_count={}",
                            updates.len()
                        ));
                    }
                    for update in updates {
                        offset = Some(update.update_id + 1);

                        let msg = match update.message {
                            Some(m) => m,
                            None => continue,
                        };

                        if msg.chat.id.to_string() != self.chat_id {
                            continue;
                        }

                        let text = match msg.text {
                            Some(t) => t,
                            None => continue,
                        };

                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            continue;
                        }

                        if let Some(req_id) = jcode_notify_email::extract_permission_id(trimmed) {
                            let (approved, message) =
                                jcode_notify_email::parse_permission_reply(trimmed);
                            if let Err(e) = crate::safety::record_permission_via_file(
                                &req_id,
                                approved,
                                "telegram_reply",
                                message,
                            ) {
                                logging::error(&format!(
                                    "Failed to record permission from Telegram for {}: {}",
                                    req_id, e
                                ));
                            } else {
                                logging::info(&format!(
                                    "Permission {} via Telegram: {}",
                                    if approved { "approved" } else { "denied" },
                                    req_id
                                ));
                                if self
                                    .send(&format!(
                                        "✅ Permission {} for `{}`",
                                        if approved { "approved" } else { "denied" },
                                        req_id
                                    ))
                                    .await
                                    .is_err()
                                {
                                    logging::warn("telegram acknowledgement failed");
                                }
                            }
                        } else {
                            let injected = runner.inject_message(trimmed, "telegram").await;
                            logging::info(&format!(
                                "telegram reply injected into session injected={}",
                                injected
                            ));
                            let ack = if injected {
                                format!("💬 Message sent to active session: _{}_", trimmed)
                            } else {
                                format!("📋 Message queued, waking agent: _{}_", trimmed)
                            };
                            if self.send(&ack).await.is_err() {
                                logging::warn("telegram acknowledgement failed");
                            }
                        }
                    }
                }
                Err(e) => {
                    logging::error(&format!("Telegram poll error: {}", e));
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                }
            }
        }
    }
}
