// Purpose: Send HTML notifications and convert unseen IMAP replies to permission decisions or directives.
// Invariants: Deduplicate message sequence numbers, strip quoted replies and let a denial override an approval match.
// Outbound module/file tree:
// crates/jcode-notify-email/src/lib.rs
// ├── crates/jcode-notify-email/src/html.rs
// ├── external: IMAP [runtime]
// ├── external: SMTP [runtime]
// ├── external: anyhow [runtime]
// ├── external: imap [runtime]
// ├── external: lettre [runtime]
// └── external: mail-parser [runtime]
// Inbound consuming file tree:
// crates/jcode-notify-email/src/lib.rs
// ├── crates/jcode-app-core/src/channel.rs
// ├── crates/jcode-app-core/src/channel/discord.rs
// ├── crates/jcode-app-core/src/channel/telegram.rs
// └── crates/jcode-app-core/src/notifications.rs
#![deny(unsafe_code)]
use anyhow::Result;

mod html;
pub use html::build_permission_email_html;
use html::markdown_to_html_email;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyAction {
    PermissionDecision {
        request_id: String,
        approved: bool,
        message: Option<String>,
    },
    DirectiveReply {
        cycle_id: String,
        text: String,
    },
}

pub struct SendEmailRequest<'a> {
    pub smtp_host: &'a str,
    pub smtp_port: u16,
    pub from: &'a str,
    pub to: &'a str,
    pub password: Option<&'a str>,
    pub subject: &'a str,
    pub body: &'a str,
    pub cycle_id: Option<&'a str>,
    pub html_override: Option<&'a str>,
}

pub async fn send_email(request: SendEmailRequest<'_>) -> Result<()> {
    use lettre::message::header::ContentType;
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

    let html_body = match request.html_override {
        Some(html) => html.to_string(),
        None => markdown_to_html_email(request.body),
    };

    let mut builder = Message::builder()
        .from(request.from.parse()?)
        .to(request.to.parse()?)
        .subject(request.subject)
        .header(ContentType::TEXT_HTML);

    if let Some(cid) = request.cycle_id {
        let msg_id = format!("<ambient-{}@jcode>", cid);
        builder = builder.message_id(Some(msg_id));
    }

    let email = builder.body(html_body)?;

    let mut transport_builder =
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(request.smtp_host)?
            .port(request.smtp_port);

    if let Some(pw) = request.password {
        transport_builder = transport_builder
            .credentials(Credentials::new(request.from.to_string(), pw.to_string()));
    }

    let transport = transport_builder.build();
    transport.send(email).await?;
    Ok(())
}

pub fn poll_imap_once(host: &str, port: u16, user: &str, pass: &str) -> Result<Vec<ReplyAction>> {
    let client = imap::ClientBuilder::new(host, port).connect()?;
    let mut session = client
        .login(user, pass)
        .map_err(|(e, _)| anyhow::anyhow!("IMAP login failed: {}", e))?;

    session.select("INBOX")?;

    let reply_search = session.search("UNSEEN HEADER In-Reply-To \"@jcode>\"")?;
    let button_search = session.search("UNSEEN SUBJECT \"[jcode-perm:\"")?;

    let mut all_seqs: Vec<_> = reply_search.into_iter().chain(button_search).collect();
    all_seqs.sort_unstable();
    all_seqs.dedup();

    if all_seqs.is_empty() {
        session.logout()?;
        return Ok(Vec::new());
    }

    let seq_set: String = all_seqs
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let mut actions = Vec::new();
    let messages = session.fetch(&seq_set, "RFC822")?;
    for message in messages.iter() {
        if let Some(body) = message.body()
            && let Some(parsed) = mail_parser::MessageParser::default().parse(body)
        {
            let in_reply_to = parsed.in_reply_to().as_text().unwrap_or("").to_string();
            let subject = parsed.subject().unwrap_or("");

            let cycle_id = if in_reply_to.contains("@jcode>") {
                in_reply_to
                    .trim_start_matches("<ambient-")
                    .trim_end_matches("@jcode>")
                    .to_string()
            } else if let Some(start) = subject.find("[jcode-perm:") {
                let rest = &subject[start + "[jcode-perm:".len()..];
                rest.split(']').next().unwrap_or("").to_string()
            } else {
                continue;
            };

            let body_text = parsed
                .body_text(0)
                .map(|s| strip_quoted_reply(&s))
                .unwrap_or_default();

            let effective_text = if body_text.trim().is_empty() {
                subject.to_string()
            } else {
                body_text
            };

            if effective_text.trim().is_empty() {
                continue;
            }

            if cycle_id.starts_with("req_") {
                let (approved, message) = parse_permission_reply(effective_text.trim());
                actions.push(ReplyAction::PermissionDecision {
                    request_id: cycle_id,
                    approved,
                    message,
                });
            } else {
                actions.push(ReplyAction::DirectiveReply {
                    cycle_id,
                    text: effective_text.trim().to_string(),
                });
            }
        }
    }

    session.store(&seq_set, "+FLAGS (\\Seen)")?;
    session.logout()?;
    Ok(actions)
}

pub fn extract_permission_id(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    for word in lower.split_whitespace() {
        if word.starts_with("req_") {
            return Some(word.to_string());
        }
    }
    None
}

pub fn parse_permission_reply(text: &str) -> (bool, Option<String>) {
    let lower = text.to_lowercase();
    let first_line = lower.lines().next().unwrap_or("").trim();

    let approve_words = [
        "approve", "approved", "yes", "lgtm", "go ahead", "ok", "sure",
    ];
    let deny_words = ["deny", "denied", "no", "reject", "rejected", "stop", "nope"];

    let has_approve = approve_words.iter().any(|w| first_line.contains(w));
    let has_deny = deny_words.iter().any(|w| first_line.contains(w));
    let approved = has_approve && !has_deny;

    let message = if text.trim().len() > 20 {
        Some(text.trim().to_string())
    } else {
        None
    };

    (approved, message)
}

fn strip_quoted_reply(text: &str) -> String {
    text.lines()
        .take_while(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with('>')
                && trimmed != "--"
                && trimmed != "-- "
                && !trimmed.starts_with("On ")
                || trimmed.is_empty()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_markdown_to_html_email() {
        let md = "**Ambient Cycle Summary:**\n\n- Cleaned 3 memories\n- Status: Complete\n";
        let html = markdown_to_html_email(md);
        assert!(html.contains("<strong>Ambient Cycle Summary:</strong>"));
        assert!(html.contains("<li>"));
        assert!(html.contains("jcode ambient mode"));
    }

    #[test]
    fn test_strip_quoted_reply() {
        let email = "Thanks, please clean up the test data.\n\n> On Mon, Feb 9, 2026 jcode wrote:\n> Ambient cycle complete.\n";
        let stripped = strip_quoted_reply(email);
        assert!(stripped.contains("clean up the test data"));
        assert!(!stripped.contains("Ambient cycle complete"));
    }

    #[test]
    fn test_strip_quoted_reply_signature() {
        let email = "Focus on memory gardening.\n--\nJeremy\n";
        let stripped = strip_quoted_reply(email);
        assert!(stripped.contains("Focus on memory gardening"));
        assert!(!stripped.contains("Jeremy"));
    }

    #[test]
    fn test_parse_permission_reply_approve() {
        let (approved, _) = parse_permission_reply("Yes, go ahead");
        assert!(approved);
        let (approved, _) = parse_permission_reply("Approved");
        assert!(approved);
        let (approved, _) = parse_permission_reply("LGTM");
        assert!(approved);
        let (approved, _) = parse_permission_reply("sure thing");
        assert!(approved);
        let (approved, _) = parse_permission_reply("ok");
        assert!(approved);
    }

    #[test]
    fn test_parse_permission_reply_deny() {
        let (approved, _) = parse_permission_reply("No, too risky");
        assert!(!approved);
        let (approved, _) = parse_permission_reply("Denied");
        assert!(!approved);
        let (approved, _) = parse_permission_reply("reject this");
        assert!(!approved);
        let (approved, _) = parse_permission_reply("nope");
        assert!(!approved);
        let (approved, _) = parse_permission_reply("Stop, don't do that");
        assert!(!approved);
    }

    #[test]
    fn test_parse_permission_reply_ambiguous_defaults_deny() {
        let (approved, _) = parse_permission_reply("hmm let me think about it");
        assert!(!approved);
        let (approved, _) = parse_permission_reply("");
        assert!(!approved);
    }

    #[test]
    fn test_parse_permission_reply_message() {
        let (_, message) = parse_permission_reply("yes");
        assert!(message.is_none());

        let (_, message) =
            parse_permission_reply("Approved, but please use a feature branch for this");
        assert!(message.is_some());
    }

    #[test]
    fn test_extract_permission_id() {
        assert_eq!(
            extract_permission_id("approve req_123"),
            Some("req_123".to_string())
        );
        assert_eq!(extract_permission_id("nothing here"), None);
    }

    #[test]
    fn test_build_permission_email_html() {
        let html = build_permission_email_html(
            "apply patch",
            "Touch Cargo.toml",
            "req_123",
            "jcode@example.com",
        );
        assert!(html.contains("Permission Request"));
        assert!(html.contains("req_123"));
        assert!(html.contains("mailto:jcode@example.com"));
    }
}
