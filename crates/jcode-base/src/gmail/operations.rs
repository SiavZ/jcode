// Purpose: List and modify mail resources and build raw messages for drafts and delivery.
// Invariants: Encode query values and MIME bytes for their respective wire formats and use the selected backend for every request.
// Outbound module/file tree:
// crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/gmail/mime_helpers.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/compose.rs
// └── crates/jcode-base/src/gmail.rs
use super::*;

impl GmailClient {
    pub async fn list_messages(
        &self,
        query: Option<&str>,
        label_ids: Option<&[&str]>,
        max_results: u32,
    ) -> Result<MessageList> {
        let mut url = format!("{}/messages?maxResults={}", GMAIL_API_BASE, max_results);

        if let Some(q) = query {
            url.push_str(&format!("&q={}", urlencoding::encode(q)));
        }
        if let Some(labels) = label_ids {
            for label in labels {
                url.push_str(&format!("&labelIds={}", label));
            }
        }

        let value = self.request(reqwest::Method::GET, &url, None).await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn get_message(&self, id: &str, format: MessageFormat) -> Result<Message> {
        let url = format!(
            "{}/messages/{}?format={}",
            GMAIL_API_BASE,
            id,
            format.as_str()
        );
        let value = self.request(reqwest::Method::GET, &url, None).await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn list_threads(&self, query: Option<&str>, max_results: u32) -> Result<ThreadList> {
        let mut url = format!("{}/threads?maxResults={}", GMAIL_API_BASE, max_results);

        if let Some(q) = query {
            url.push_str(&format!("&q={}", urlencoding::encode(q)));
        }

        let value = self.request(reqwest::Method::GET, &url, None).await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn get_thread(&self, id: &str) -> Result<Thread> {
        // Full format so message parts (and therefore attachment filenames)
        // are available; metadata format omits the MIME tree.
        let url = format!("{}/threads/{}?format=full", GMAIL_API_BASE, id);
        let value = self.request(reqwest::Method::GET, &url, None).await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn list_labels(&self) -> Result<Vec<Label>> {
        let url = format!("{}/labels", GMAIL_API_BASE);
        #[derive(Deserialize)]
        struct LabelList {
            labels: Option<Vec<Label>>,
        }

        let value = self.request(reqwest::Method::GET, &url, None).await?;
        let list: LabelList = serde_json::from_value(value)?;
        match list.labels {
            Some(labels) => Ok(labels),
            None => Ok(Vec::new()),
        }
    }

    pub async fn create_draft(
        &self,
        to: &str,
        subject: &str,
        body: &str,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
    ) -> Result<Draft> {
        self.create_draft_with_attachments(
            &Recipients::to(to),
            subject,
            body,
            in_reply_to,
            thread_id,
            &[],
        )
        .await
    }

    /// Create a draft, optionally with file attachments. When `attachments` is
    /// empty this produces the same plain-text draft as `create_draft`;
    /// otherwise it builds a `multipart/mixed` MIME body with each file
    /// base64-encoded.
    pub async fn create_draft_with_attachments(
        &self,
        recipients: &Recipients<'_>,
        subject: &str,
        body: &str,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
        attachments: &[std::path::PathBuf],
    ) -> Result<Draft> {
        let url = format!("{}/drafts", GMAIL_API_BASE);

        let raw = build_raw_mime(recipients, subject, body, in_reply_to, attachments)?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.as_bytes());

        let mut message = json!({ "raw": encoded });
        if let Some(tid) = thread_id {
            message["threadId"] = Value::String(tid.to_string());
        }

        let payload = json!({ "message": message });

        let value = self
            .request(reqwest::Method::POST, &url, Some(payload))
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn send_draft(&self, draft_id: &str) -> Result<Message> {
        let url = format!("{}/drafts/send", GMAIL_API_BASE);
        let payload = json!({ "id": draft_id });

        let value = self
            .request(reqwest::Method::POST, &url, Some(payload))
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    /// List drafts, newest first, returning lightweight refs.
    pub async fn list_drafts(&self, max_results: u32) -> Result<Vec<Draft>> {
        let url = format!("{}/drafts?maxResults={}", GMAIL_API_BASE, max_results);
        #[derive(Deserialize)]
        struct DraftList {
            drafts: Option<Vec<Draft>>,
        }
        let value = self.request(reqwest::Method::GET, &url, None).await?;
        let list: DraftList = serde_json::from_value(value)?;
        match list.drafts {
            Some(drafts) => Ok(drafts),
            None => Ok(Vec::new()),
        }
    }

    /// Fetch a single draft including its full message (headers + body).
    pub async fn get_draft(&self, draft_id: &str) -> Result<DraftFull> {
        let url = format!("{}/drafts/{}?format=full", GMAIL_API_BASE, draft_id);
        let value = self.request(reqwest::Method::GET, &url, None).await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Replace a draft's content in place. Gmail drafts are immutable
    /// messages under a stable draft ID, so updating means PUTting a full new
    /// message; the draft ID stays the same.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_draft(
        &self,
        draft_id: &str,
        recipients: &Recipients<'_>,
        subject: &str,
        body: &str,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
        attachments: &[std::path::PathBuf],
    ) -> Result<Draft> {
        let url = format!("{}/drafts/{}", GMAIL_API_BASE, draft_id);
        let raw = build_raw_mime(recipients, subject, body, in_reply_to, attachments)?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.as_bytes());
        let mut message = json!({ "raw": encoded });
        if let Some(tid) = thread_id {
            message["threadId"] = Value::String(tid.to_string());
        }
        let payload = json!({ "id": draft_id, "message": message });
        let value = self
            .request(reqwest::Method::PUT, &url, Some(payload))
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Permanently delete a draft (drafts do not go to Trash).
    pub async fn delete_draft(&self, draft_id: &str) -> Result<()> {
        let url = format!("{}/drafts/{}", GMAIL_API_BASE, draft_id);
        self.request(reqwest::Method::DELETE, &url, None).await?;
        Ok(())
    }

    pub async fn send_message(
        &self,
        to: &str,
        subject: &str,
        body: &str,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
    ) -> Result<Message> {
        self.send_message_with_attachments(
            &Recipients::to(to),
            subject,
            body,
            in_reply_to,
            thread_id,
            &[],
        )
        .await
    }

    /// Send a message, optionally with file attachments. When `attachments` is
    /// empty this produces the same plain-text message as `send_message`;
    /// otherwise it builds a `multipart/mixed` MIME body with each file
    /// base64-encoded.
    pub async fn send_message_with_attachments(
        &self,
        recipients: &Recipients<'_>,
        subject: &str,
        body: &str,
        in_reply_to: Option<&str>,
        thread_id: Option<&str>,
        attachments: &[std::path::PathBuf],
    ) -> Result<Message> {
        let url = format!("{}/messages/send", GMAIL_API_BASE);

        let raw = build_raw_mime(recipients, subject, body, in_reply_to, attachments)?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.as_bytes());

        let mut message = json!({ "raw": encoded });
        if let Some(tid) = thread_id {
            message["threadId"] = Value::String(tid.to_string());
        }

        let value = self
            .request(reqwest::Method::POST, &url, Some(message))
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    pub async fn trash_message(&self, id: &str) -> Result<()> {
        let url = format!("{}/messages/{}/trash", GMAIL_API_BASE, id);
        self.request(reqwest::Method::POST, &url, None).await?;
        Ok(())
    }

    pub async fn modify_labels(
        &self,
        id: &str,
        add_labels: &[&str],
        remove_labels: &[&str],
    ) -> Result<()> {
        let url = format!("{}/messages/{}/modify", GMAIL_API_BASE, id);
        let payload = json!({
            "addLabelIds": add_labels,
            "removeLabelIds": remove_labels,
        });
        self.request(reqwest::Method::POST, &url, Some(payload))
            .await?;
        Ok(())
    }
}
