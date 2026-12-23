// Purpose: Deserialize Gmail messages, threads, drafts and labels and extract readable bodies and attachment metadata.
// Invariants: Search headers case-insensitively and walk nested MIME parts without treating every body as an attachment.
// Outbound module/file tree:
// crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: base64 [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/message_formatting.rs
// ├── crates/jcode-base/src/gmail/mime_tests.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// └── crates/jcode-base/src/gmail/tests.rs
use super::*;

#[derive(Debug, Clone, Copy)]
pub enum MessageFormat {
    Full,
    Metadata,
}

impl MessageFormat {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            MessageFormat::Full => "full",
            MessageFormat::Metadata => "metadata",
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MessageList {
    pub messages: Option<Vec<MessageRef>>,
    #[serde(rename = "nextPageToken")]
    pub next_page_token: Option<String>,
    #[serde(rename = "resultSizeEstimate")]
    pub result_size_estimate: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MessageRef {
    pub id: String,
    #[serde(rename = "threadId")]
    pub thread_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Message {
    pub id: String,
    #[serde(rename = "threadId")]
    pub thread_id: Option<String>,
    #[serde(rename = "labelIds")]
    pub label_ids: Option<Vec<String>>,
    pub snippet: Option<String>,
    pub payload: Option<MessagePayload>,
    #[serde(rename = "internalDate")]
    pub internal_date: Option<String>,
    #[serde(rename = "sizeEstimate")]
    pub size_estimate: Option<u32>,
}

impl Message {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.payload.as_ref().and_then(|p| {
            p.headers.as_ref().and_then(|headers| {
                headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case(name))
                    .map(|h| h.value.as_str())
            })
        })
    }

    pub fn subject(&self) -> Option<&str> {
        self.header("Subject")
    }

    pub fn from(&self) -> Option<&str> {
        self.header("From")
    }

    pub fn date(&self) -> Option<&str> {
        self.header("Date")
    }

    pub fn body_text(&self) -> Option<String> {
        self.payload.as_ref().and_then(|p| p.extract_text())
    }

    /// All attachment parts (parts with a non-empty filename), flattened
    /// across nested multipart structures.
    pub fn attachments(&self) -> Vec<AttachmentInfo> {
        let mut out = Vec::new();
        if let Some(ref payload) = self.payload {
            payload.collect_attachments(&mut out);
        }
        out
    }
}

/// Summary of one attachment part on a message.
#[derive(Debug, Clone)]
pub struct AttachmentInfo {
    pub filename: String,
    pub mime_type: Option<String>,
    pub size: Option<u32>,
    pub attachment_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MessagePayload {
    #[serde(rename = "mimeType")]
    pub mime_type: Option<String>,
    pub filename: Option<String>,
    pub headers: Option<Vec<Header>>,
    pub body: Option<MessageBody>,
    pub parts: Option<Vec<MessagePayload>>,
}

impl MessagePayload {
    fn collect_attachments(&self, out: &mut Vec<AttachmentInfo>) {
        if let Some(ref filename) = self.filename
            && !filename.is_empty()
        {
            out.push(AttachmentInfo {
                filename: filename.clone(),
                mime_type: self.mime_type.clone(),
                size: self.body.as_ref().and_then(|b| b.size),
                attachment_id: self.body.as_ref().and_then(|b| b.attachment_id.clone()),
            });
        }
        if let Some(ref parts) = self.parts {
            for part in parts {
                part.collect_attachments(out);
            }
        }
    }

    fn extract_text(&self) -> Option<String> {
        if self.mime_type.as_deref() == Some("text/plain")
            && let Some(data) = self.body.as_ref().and_then(|body| body.data.as_ref())
        {
            use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
            match URL_SAFE_NO_PAD
                .decode(data)
                .or_else(|_| URL_SAFE.decode(data))
            {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => return Some(text),
                    Err(error) => {
                        crate::logging::debug(&format!("Gmail text part is not UTF-8: {error}"));
                        return None;
                    }
                },
                Err(error) => {
                    crate::logging::debug(&format!("Invalid Gmail text part encoding: {error}"))
                }
            }
        }
        self.parts.as_ref()?.iter().find_map(Self::extract_text)
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MessageBody {
    pub size: Option<u32>,
    pub data: Option<String>,
    #[serde(rename = "attachmentId")]
    pub attachment_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ThreadList {
    pub threads: Option<Vec<ThreadRef>>,
    #[serde(rename = "nextPageToken")]
    pub next_page_token: Option<String>,
    #[serde(rename = "resultSizeEstimate")]
    pub result_size_estimate: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ThreadRef {
    pub id: String,
    pub snippet: Option<String>,
    #[serde(rename = "historyId")]
    pub history_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Thread {
    pub id: String,
    pub messages: Option<Vec<Message>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Label {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub label_type: Option<String>,
    #[serde(rename = "messagesTotal")]
    pub messages_total: Option<u32>,
    #[serde(rename = "messagesUnread")]
    pub messages_unread: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Draft {
    pub id: String,
    pub message: Option<MessageRef>,
}

/// A draft fetched with its full message, used to merge partial updates.
#[derive(Debug, Deserialize, Serialize)]
pub struct DraftFull {
    pub id: String,
    pub message: Option<Message>,
}
