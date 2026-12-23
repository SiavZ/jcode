// Purpose: Connect a managed mailbox, search messages and threads, and dispatch drafts, sends and label operations.
// Invariants: Allow connection before the configured gate, retain the list alias and enforce access and confirmation checks.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/message_formatting.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// └── crates/jcode-app-core/src/tool/registry_builtins.rs
use super::{Tool, ToolContext, ToolOutput};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::gmail::{self, GmailClient, MessageFormat};

mod compose;
use compose::GmailInput;
pub use compose::GmailTool;

impl GmailTool {
    pub fn new() -> Self {
        Self {
            client: GmailClient::new(),
        }
    }
}

#[async_trait]
impl Tool for GmailTool {
    fn name(&self) -> &str {
        "gmail"
    }

    fn description(&self) -> &str {
        "Use Gmail."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "intent": super::intent_schema_property(),
                "action": {
                    "type": "string",
                    "enum": ["connect", "search", "read", "draft", "update_draft", "list_drafts", "delete_draft", "send", "send_draft", "threads", "thread", "labels", "trash", "modify_labels"],
                    "description": "Action. 'connect' runs browser OAuth. Revise drafts with 'update_draft' + draft_id, not a new draft."
                },
                "query": { "type": "string" },
                "message_id": { "type": "string" },
                "thread_id": { "type": "string" },
                "draft_id": { "type": "string" },
                "to": { "type": "string" },
                "cc": {
                    "type": "string",
                    "description": "Comma-separated Cc addresses (draft/send/update_draft)."
                },
                "bcc": {
                    "type": "string",
                    "description": "Comma-separated Bcc addresses. On update_draft, omit to keep, \"\" to clear."
                },
                "subject": { "type": "string" },
                "body": { "type": "string" },
                "in_reply_to": { "type": "string" },
                "max_results": { "type": "integer" },
                "label_ids": { "type": "array", "items": { "type": "string" } },
                "add_labels": { "type": "array", "items": { "type": "string" } },
                "remove_labels": { "type": "array", "items": { "type": "string" } },
                "confirmed": {
                    "type": "boolean",
                    "description": "Confirm."
                },
                "attachments": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Absolute file paths to attach (for draft/send actions)."
                }
            }
        })
    }

    async fn execute(&self, input: Value, _ctx: ToolContext) -> Result<ToolOutput> {
        let params: GmailInput = serde_json::from_value(input)?;
        let max = params.max_results.unwrap_or(10).min(50);

        // The connect action sets up the Composio managed backend by opening a
        // browser OAuth screen for the user to approve. It runs before the
        // is_configured gate so it can establish the very first connection.
        if params.action == "connect" {
            if !self.client.supports_connect() {
                return Ok(ToolOutput::new(
                    "The 'connect' action is only available with the Composio Gmail backend. \
                     Set JCODE_GMAIL_BACKEND=composio and COMPOSIO_API_KEY, then retry. \
                     For the default backend, run `jcode login google` instead.",
                ));
            }
            let no_browser = crate::auth::browser_suppressed(false);
            match self.client.connect(!no_browser).await {
                Ok(conn) => {
                    let who = conn
                        .email
                        .clone()
                        .unwrap_or_else(|| "your Gmail account".to_string());
                    return Ok(ToolOutput::new(format!(
                        "Gmail connected via Composio for {}. You can now search, read, draft, and send email.",
                        who
                    )));
                }
                Err(e) => {
                    return Ok(ToolOutput::new(format!("Gmail connect failed: {}", e)));
                }
            }
        }

        if !self.client.is_configured() {
            return Ok(ToolOutput::new(self.client.not_configured_message()));
        }

        if self.client.needs_connection() {
            return Ok(ToolOutput::new(
                "Gmail (Composio backend) has no connected account yet. Run the gmail tool with \
                 action 'connect' to authorize your Gmail account, then retry.",
            ));
        }

        match params.action.as_str() {
            // Keep the old spelling callable for replayed transcripts, but expose only search.
            "search" | "list" => {
                let query = params.query.as_deref();
                let label_refs: Vec<&str> = params
                    .label_ids
                    .as_ref()
                    .map(|v| v.iter().map(|s| s.as_str()).collect())
                    .unwrap_or_default();
                let labels = if label_refs.is_empty() {
                    None
                } else {
                    Some(label_refs.as_slice())
                };

                let list = self.client.list_messages(query, labels, max).await?;
                let msgs = list.messages.unwrap_or_default();

                if msgs.is_empty() {
                    return Ok(ToolOutput::new("No messages found."));
                }

                let mut results = Vec::new();
                for (i, msg_ref) in msgs.iter().enumerate().take(max as usize) {
                    match self
                        .client
                        .get_message(&msg_ref.id, MessageFormat::Metadata)
                        .await
                    {
                        Ok(msg) => {
                            results.push(format!(
                                "{}. {}\n   From: {}\n   Date: {}\n   ID: {}",
                                i + 1,
                                msg.subject().unwrap_or("(no subject)"),
                                msg.from().unwrap_or("(unknown)"),
                                msg.date().unwrap_or(""),
                                msg.id,
                            ));
                        }
                        Err(e) => {
                            results.push(format!(
                                "{}. [error fetching {}: {}]",
                                i + 1,
                                msg_ref.id,
                                e
                            ));
                        }
                    }
                }

                let header = if let Some(q) = query {
                    format!("Search results for \"{}\" ({} found):", q, msgs.len())
                } else {
                    format!("Recent messages ({} shown):", results.len())
                };

                Ok(ToolOutput::new(format!(
                    "{}\n\n{}",
                    header,
                    results.join("\n\n")
                )))
            }

            "read" => {
                let id = params
                    .message_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("message_id is required for read action"))?;

                let msg = self.client.get_message(id, MessageFormat::Full).await?;
                Ok(ToolOutput::new(gmail::format_message_full(&msg)))
            }

            "threads" => {
                let query = params.query.as_deref();
                let list = self.client.list_threads(query, max).await?;
                let threads = list.threads.unwrap_or_default();

                if threads.is_empty() {
                    return Ok(ToolOutput::new("No threads found."));
                }

                let mut results = Vec::new();
                for (i, t) in threads.iter().enumerate() {
                    results.push(format!(
                        "{}. {}\n   ID: {}",
                        i + 1,
                        t.snippet.as_deref().unwrap_or("(no snippet)"),
                        t.id,
                    ));
                }

                Ok(ToolOutput::new(format!(
                    "Threads ({}):\n\n{}",
                    threads.len(),
                    results.join("\n\n")
                )))
            }

            "thread" => {
                let id = params
                    .thread_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("thread_id is required for thread action"))?;

                // Accept a message ID too: if the thread lookup fails, try
                // resolving the ID as a message and use its containing thread.
                let thread = match self.client.get_thread(id).await {
                    Ok(t) => t,
                    Err(thread_err) => {
                        match self.client.get_message(id, MessageFormat::Metadata).await {
                            Ok(msg) => {
                                let tid = msg.thread_id.ok_or(thread_err)?;
                                self.client.get_thread(&tid).await?
                            }
                            Err(_) => return Err(thread_err),
                        }
                    }
                };
                let thread_id = thread.id.clone();
                let messages = thread.messages.unwrap_or_default();

                if messages.is_empty() {
                    return Ok(ToolOutput::new("Thread has no messages."));
                }

                let mut results = Vec::new();
                for (i, msg) in messages.iter().enumerate() {
                    let mut entry = format!(
                        "--- Message {} ---\nID: {}\nFrom: {}\nDate: {}\nSubject: {}\nSnippet: {}",
                        i + 1,
                        msg.id,
                        msg.from().unwrap_or("(unknown)"),
                        msg.date().unwrap_or(""),
                        msg.subject().unwrap_or("(no subject)"),
                        msg.snippet.as_deref().unwrap_or(""),
                    );
                    let attachments = msg.attachments();
                    if !attachments.is_empty() {
                        entry.push_str(&format!(
                            "\nAttachments ({}):\n{}",
                            attachments.len(),
                            gmail::format_attachment_lines(&attachments)
                        ));
                    }
                    results.push(entry);
                }

                Ok(ToolOutput::new(format!(
                    "Thread {} ({} messages):\n\n{}",
                    thread_id,
                    messages.len(),
                    results.join("\n\n")
                )))
            }

            "labels" => {
                let labels = self.client.list_labels().await?;
                let mut results = Vec::new();
                for label in &labels {
                    let unread = label
                        .messages_unread
                        .map(|u| format!(" ({} unread)", u))
                        .unwrap_or_default();
                    let total = label
                        .messages_total
                        .map(|t| format!(" [{} total]", t))
                        .unwrap_or_default();
                    results.push(format!(
                        "- {} (id: {}){}{}",
                        label.name, label.id, unread, total
                    ));
                }
                Ok(ToolOutput::new(format!("Labels:\n{}", results.join("\n"))))
            }

            "draft" => self.draft(&params).await,
            "send" => self.send(&params).await,
            "update_draft" => self.update_draft(&params).await,
            "list_drafts" => {
                let drafts = self.client.list_drafts(max).await?;
                if drafts.is_empty() {
                    return Ok(ToolOutput::new("No drafts found."));
                }
                let mut results = Vec::new();
                for (i, d) in drafts.iter().enumerate() {
                    match self.client.get_draft(&d.id).await {
                        Ok(full) => {
                            let m = full.message.as_ref();
                            let recipients = m
                                .map(|m| gmail::format_recipient_lines(m, "   "))
                                .filter(|r| !r.is_empty())
                                .unwrap_or_else(|| "   To: (none)".to_string());
                            results.push(format!(
                                "{}. {}\n{}\n   Snippet: {}\n   Draft ID: {}",
                                i + 1,
                                m.and_then(|m| m.subject()).unwrap_or("(no subject)"),
                                recipients,
                                m.and_then(|m| m.snippet.as_deref()).unwrap_or(""),
                                d.id,
                            ));
                        }
                        Err(e) => results.push(format!(
                            "{}. [error fetching draft {}: {}]",
                            i + 1,
                            d.id,
                            e
                        )),
                    }
                }
                Ok(ToolOutput::new(format!(
                    "Drafts ({}):\n\n{}",
                    drafts.len(),
                    results.join("\n\n")
                )))
            }

            "delete_draft" => {
                let draft_id = params.draft_id.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("'draft_id' is required for delete_draft action")
                })?;
                if params.confirmed != Some(true) {
                    return Ok(ToolOutput::new(format!(
                        "CONFIRMATION REQUIRED: Permanently delete draft {}? Drafts do not go to Trash.\n\n\
                         To confirm, call gmail again with action 'delete_draft', draft_id '{}', and confirmed: true.",
                        draft_id, draft_id
                    )));
                }
                self.client.delete_draft(draft_id).await?;
                Ok(ToolOutput::new(format!("Draft {} deleted.", draft_id)))
            }

            "send_draft" => {
                if !self.client.can_send() {
                    return Ok(ToolOutput::new(
                        "Send is not available. Your Gmail access is configured as Read & Draft Only (API-level restriction).\n\
                         Open Gmail to send the draft manually.\n\
                         To enable sending, rerun `jcode login google --google-access-tier full`.",
                    ));
                }

                let draft_id = params.draft_id.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("'draft_id' is required for send_draft action")
                })?;

                if params.confirmed != Some(true) {
                    return Ok(ToolOutput::new(format!(
                        "CONFIRMATION REQUIRED: Send draft {}?\n\n\
                         To confirm, call gmail again with action 'send_draft', draft_id '{}', and confirmed: true.",
                        draft_id, draft_id
                    )));
                }

                let msg = self.client.send_draft(draft_id).await?;
                Ok(ToolOutput::new(format!(
                    "Draft sent successfully.\nMessage ID: {}",
                    msg.id
                )))
            }

            "trash" => {
                if !self.client.can_delete() {
                    return Ok(ToolOutput::new(
                        "Trash is not available. Your Gmail access is configured as Read & Draft Only (API-level restriction).\n\
                         To enable delete, rerun `jcode login google --google-access-tier full`.",
                    ));
                }

                let id = params
                    .message_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("'message_id' is required for trash action"))?;

                if params.confirmed != Some(true) {
                    return Ok(ToolOutput::new(format!(
                        "CONFIRMATION REQUIRED: Move message {} to trash?\n\n\
                         To confirm, call gmail again with action 'trash', message_id '{}', and confirmed: true.",
                        id, id
                    )));
                }

                self.client.trash_message(id).await?;
                Ok(ToolOutput::new(format!("Message {} moved to trash.", id)))
            }

            "modify_labels" => {
                let id = params
                    .message_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("'message_id' is required for modify_labels"))?;

                let add: Vec<&str> = params
                    .add_labels
                    .as_ref()
                    .map(|v| v.iter().map(|s| s.as_str()).collect())
                    .unwrap_or_default();
                let remove: Vec<&str> = params
                    .remove_labels
                    .as_ref()
                    .map(|v| v.iter().map(|s| s.as_str()).collect())
                    .unwrap_or_default();

                self.client.modify_labels(id, &add, &remove).await?;
                Ok(ToolOutput::new(format!(
                    "Labels modified on message {}.\nAdded: {:?}\nRemoved: {:?}",
                    id, add, remove
                )))
            }

            other => Ok(ToolOutput::new(format!(
                "Unknown gmail action: '{}'. Valid actions: search, read, list, draft, update_draft, list_drafts, delete_draft, send, send_draft, threads, thread, labels, trash, modify_labels",
                other
            ))),
        }
    }
}
