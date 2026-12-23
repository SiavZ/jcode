// Purpose: Resolve replies, check attachments, merge draft revisions and submit confirmed mail.
// Invariants: Preserve omitted headers and threading, allow explicit clearing and warn when prior attachments are dropped.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// └── crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
use crate::gmail::{self, GmailClient, MessageFormat};
use crate::tool::ToolOutput;
use anyhow::Result;
use serde::Deserialize;

pub struct GmailTool {
    pub(super) client: GmailClient,
}

impl GmailTool {
    /// Resolve reply parameters into a usable (In-Reply-To header, threadId).
    ///
    /// Models pass Gmail API message IDs (hex, from search/read output) as
    /// `in_reply_to`, but MIME threading needs the RFC 5322 Message-ID header
    /// and the Gmail API needs the containing threadId. Silently sending
    /// without either starts a new conversation, so look the message up and
    /// fail loudly when it cannot be resolved.
    async fn resolve_reply(
        &self,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
    ) -> Result<(Option<String>, Option<String>)> {
        let Some(reply_ref) = in_reply_to else {
            return Ok((None, thread_id.map(str::to_string)));
        };
        // Already an RFC 5322 Message-ID (contains '@', usually in <...>).
        if reply_ref.contains('@') {
            return Ok((Some(reply_ref.to_string()), thread_id.map(str::to_string)));
        }
        let msg = self
            .client
            .get_message(reply_ref, MessageFormat::Metadata)
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "in_reply_to '{}' is not an RFC 5322 Message-ID and could not be \
                     resolved as a Gmail message ID: {}. The reply was NOT sent.",
                    reply_ref,
                    e
                )
            })?;
        let header_id = msg.header("Message-ID").map(str::to_string);
        let resolved_thread = thread_id.map(str::to_string).or(msg.thread_id.clone());
        if header_id.is_none() && resolved_thread.is_none() {
            anyhow::bail!(
                "Message '{}' has no Message-ID header or threadId; cannot thread the reply. \
                 The reply was NOT sent.",
                reply_ref
            );
        }
        Ok((header_id, resolved_thread))
    }
    pub(super) async fn draft(&self, params: &GmailInput) -> Result<ToolOutput> {
        let to = params
            .to
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("'to' is required for draft action"))?;
        let subject = params.subject.as_deref().unwrap_or("");
        let body = params.body.as_deref().unwrap_or("");

        let attachments: Vec<std::path::PathBuf> = params
            .attachments
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
        for path in &attachments {
            if !path.is_file() {
                return Ok(ToolOutput::new(format!(
                    "Attachment not found or not a file: {}",
                    path.display()
                )));
            }
        }

        let (reply_header, reply_thread) = self
            .resolve_reply(params.in_reply_to.as_deref(), params.thread_id.as_deref())
            .await?;
        let recipients = gmail::Recipients {
            to,
            cc: params.cc.as_deref(),
            bcc: params.bcc.as_deref(),
        };
        let draft = self
            .client
            .create_draft_with_attachments(
                &recipients,
                subject,
                body,
                reply_header.as_deref(),
                reply_thread.as_deref(),
                &attachments,
            )
            .await?;

        let attach_line = if attachments.is_empty() {
            String::new()
        } else {
            format!(
                "Attachments ({}):\n{}\n",
                attachments.len(),
                attachments
                    .iter()
                    .map(|p| format!("  - {}", p.display()))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        Ok(ToolOutput::new(format!(
            "Draft created successfully.\nDraft ID: {}\n{}\nSubject: {}\n{}\nTo send this draft, use action 'send_draft' with draft_id '{}' and confirmed: true.",
            draft.id,
            recipient_summary(&recipients),
            subject,
            attach_line,
            draft.id
        )))
    }

    pub(super) async fn send(&self, params: &GmailInput) -> Result<ToolOutput> {
        if !self.client.can_send() {
            return Ok(ToolOutput::new(
                "Send is not available. Your Gmail access is configured as Read & Draft Only (API-level restriction).\n\
                 The draft has been created - open Gmail to send it manually.\n\
                 To enable sending, rerun `jcode login google --google-access-tier full`.",
            ));
        }

        let to = params
            .to
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("'to' is required for send action"))?;
        let subject = params.subject.as_deref().unwrap_or("");
        let body = params.body.as_deref().unwrap_or("");
        let recipients = gmail::Recipients {
            to,
            cc: params.cc.as_deref(),
            bcc: params.bcc.as_deref(),
        };

        let attachments: Vec<std::path::PathBuf> = params
            .attachments
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
        for path in &attachments {
            if !path.is_file() {
                return Ok(ToolOutput::new(format!(
                    "Attachment not found or not a file: {}",
                    path.display()
                )));
            }
        }

        if params.confirmed != Some(true) {
            let attach_line = if attachments.is_empty() {
                String::new()
            } else {
                format!(
                    "Attachments:\n{}\n",
                    attachments
                        .iter()
                        .map(|p| format!("  - {}", p.display()))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };
            return Ok(ToolOutput::new(format!(
                "CONFIRMATION REQUIRED: Send this email?\n\n\
                 {}\n\
                 Subject: {}\n\
                 {}\
                 Body:\n{}\n\n\
                 To confirm, call gmail again with the same parameters and confirmed: true.",
                recipient_summary(&recipients),
                subject,
                attach_line,
                body
            )));
        }

        let (reply_header, reply_thread) = self
            .resolve_reply(params.in_reply_to.as_deref(), params.thread_id.as_deref())
            .await?;
        let msg = self
            .client
            .send_message_with_attachments(
                &recipients,
                subject,
                body,
                reply_header.as_deref(),
                reply_thread.as_deref(),
                &attachments,
            )
            .await?;

        Ok(ToolOutput::new(format!(
            "Email sent successfully.\nMessage ID: {}\nThread ID: {}\n{}\nSubject: {}\nAttachments: {}",
            msg.id,
            msg.thread_id.as_deref().unwrap_or("(new thread)"),
            recipient_summary(&recipients),
            subject,
            attachments.len()
        )))
    }

    pub(super) async fn update_draft(&self, params: &GmailInput) -> Result<ToolOutput> {
        let draft_id = params
            .draft_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("'draft_id' is required for update_draft action"))?;

        let attachments: Vec<std::path::PathBuf> = params
            .attachments
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
        for path in &attachments {
            if !path.is_file() {
                return Ok(ToolOutput::new(format!(
                    "Attachment not found or not a file: {}",
                    path.display()
                )));
            }
        }

        // Merge: any field the caller omits keeps the draft's current
        // value, including reply threading, so a revision stays a reply.
        let existing = self.client.get_draft(draft_id).await?;
        let current = existing.message.as_ref();
        let merged = merge_draft_fields(
            current,
            DraftFieldInput {
                to: params.to.as_deref(),
                cc: params.cc.as_deref(),
                bcc: params.bcc.as_deref(),
                subject: params.subject.as_deref(),
                body: params.body.as_deref(),
            },
        );
        let Some(to) = merged.to else {
            anyhow::bail!(
                "Draft {} has no recipient; pass 'to' to update it.",
                draft_id
            );
        };

        let (reply_header, reply_thread) = if params.in_reply_to.is_some() {
            self.resolve_reply(params.in_reply_to.as_deref(), params.thread_id.as_deref())
                .await?
        } else {
            (
                merged.in_reply_to,
                params
                    .thread_id
                    .clone()
                    .or_else(|| current.and_then(|m| m.thread_id.clone())),
            )
        };

        let dropped_attachments = attachments.is_empty()
            && current
                .map(|m| !m.attachments().is_empty())
                .unwrap_or(false);

        let recipients = gmail::Recipients {
            to: &to,
            cc: merged.cc.as_deref(),
            bcc: merged.bcc.as_deref(),
        };
        let draft = self
            .client
            .update_draft(
                draft_id,
                &recipients,
                &merged.subject,
                &merged.body,
                reply_header.as_deref(),
                reply_thread.as_deref(),
                &attachments,
            )
            .await?;

        let warn = if dropped_attachments {
            "\nNote: the previous draft had attachments; they were not carried over. Pass 'attachments' to re-attach."
        } else {
            ""
        };
        Ok(ToolOutput::new(format!(
            "Draft updated in place.\nDraft ID: {}\n{}\nSubject: {}\nBody:\n{}{}\n\nTo send this draft, use action 'send_draft' with draft_id '{}' and confirmed: true.",
            draft.id,
            recipient_summary(&recipients),
            merged.subject,
            merged.body,
            warn,
            draft.id
        )))
    }
}

#[derive(Deserialize)]
pub(super) struct GmailInput {
    pub(super) action: String,
    #[serde(default)]
    pub(super) query: Option<String>,
    #[serde(default)]
    pub(super) message_id: Option<String>,
    #[serde(default)]
    pub(super) thread_id: Option<String>,
    #[serde(default)]
    pub(super) draft_id: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    cc: Option<String>,
    #[serde(default)]
    bcc: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    in_reply_to: Option<String>,
    #[serde(default)]
    pub(super) max_results: Option<u32>,
    #[serde(default)]
    pub(super) label_ids: Option<Vec<String>>,
    #[serde(default)]
    pub(super) add_labels: Option<Vec<String>>,
    #[serde(default)]
    pub(super) remove_labels: Option<Vec<String>>,
    #[serde(default)]
    pub(super) confirmed: Option<bool>,
    #[serde(default)]
    attachments: Option<Vec<String>>,
}

/// "To: ..." plus Cc/Bcc lines when set, for tool confirmations.
fn recipient_summary(recipients: &gmail::Recipients<'_>) -> String {
    let mut out = format!("To: {}", recipients.to);
    for (name, value) in [("Cc", recipients.cc), ("Bcc", recipients.bcc)] {
        if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
            out.push_str(&format!("\n{}: {}", name, v));
        }
    }
    out
}

/// Caller-supplied fields for a draft update. `None` keeps the draft's
/// current value; for Cc/Bcc an empty string clears the header.
#[derive(Default)]
struct DraftFieldInput<'a> {
    to: Option<&'a str>,
    cc: Option<&'a str>,
    bcc: Option<&'a str>,
    subject: Option<&'a str>,
    body: Option<&'a str>,
}

/// Resolved fields for a draft update after merging caller input over the
/// draft's current content.
#[derive(Debug, PartialEq)]
struct MergedDraft {
    to: Option<String>,
    cc: Option<String>,
    bcc: Option<String>,
    subject: String,
    body: String,
    in_reply_to: Option<String>,
}

fn merge_draft_fields(current: Option<&gmail::Message>, input: DraftFieldInput<'_>) -> MergedDraft {
    let keep = |value: Option<&str>, header: &str| -> Option<String> {
        value
            .map(str::to_string)
            .or_else(|| current.and_then(|m| m.header(header)).map(str::to_string))
            .filter(|v| !v.trim().is_empty())
    };
    MergedDraft {
        to: keep(input.to, "To"),
        cc: keep(input.cc, "Cc"),
        bcc: keep(input.bcc, "Bcc"),
        subject: input
            .subject
            .map(str::to_string)
            .or_else(|| current.and_then(|m| m.subject()).map(str::to_string))
            .unwrap_or_default(),
        body: input
            .body
            .map(str::to_string)
            .or_else(|| current.and_then(|m| m.body_text()))
            .unwrap_or_default(),
        in_reply_to: current
            .and_then(|m| m.header("In-Reply-To"))
            .map(str::to_string),
    }
}

#[cfg(test)]
#[path = "draft_merge_tests.rs"]
mod draft_merge_tests;
