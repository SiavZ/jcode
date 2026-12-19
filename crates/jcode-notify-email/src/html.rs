// Purpose: Render permission decision links and Markdown summaries for ambient email.
// Invariants: Encode decision subjects and bodies and retain the request identifier in both mailto links.
// Outbound module/file tree:
// crates/jcode-notify-email/src/html.rs
// ├── external: chrono [runtime]
// ├── external: pulldown-cmark [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-notify-email/src/html.rs
// └── crates/jcode-notify-email/src/lib.rs
pub fn build_permission_email_html(
    action: &str,
    description: &str,
    request_id: &str,
    reply_to: &str,
) -> String {
    let now = chrono::Utc::now();
    let timestamp = now.format("%Y-%m-%d %H:%M:%S UTC").to_string();

    let approve_subj_raw = format!("[jcode-perm:{}] Approved", request_id);
    let deny_subj_raw = format!("[jcode-perm:{}] Denied", request_id);
    let approve_subject = urlencoding::encode(&approve_subj_raw);
    let deny_subject = urlencoding::encode(&deny_subj_raw);
    let approve_body = urlencoding::encode("Approved");
    let deny_body = urlencoding::encode("Denied");

    let approve_href = format!(
        "mailto:{}?subject={}&body={}",
        reply_to, approve_subject, approve_body
    );
    let deny_href = format!(
        "mailto:{}?subject={}&body={}",
        reply_to, deny_subject, deny_body
    );

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<style>
  body {{
    font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
    color: #1a1a1a;
    line-height: 1.6;
    max-width: 640px;
    margin: 0 auto;
    padding: 20px;
    background: #f5f5f5;
  }}
  .container {{
    background: #ffffff;
    border-radius: 8px;
    padding: 24px 28px;
    border: 1px solid #e0e0e0;
  }}
  h1 {{
    font-size: 1.3em;
    color: #2d2d2d;
    border-bottom: 2px solid #f59e0b;
    padding-bottom: 6px;
    margin-top: 0;
  }}
  .field {{
    margin-bottom: 12px;
  }}
  .field-label {{
    font-weight: 600;
    color: #555;
    font-size: 0.85em;
    text-transform: uppercase;
    letter-spacing: 0.5px;
  }}
  .field-value {{
    margin-top: 2px;
    color: #1a1a1a;
  }}
  .request-id {{
    font-family: monospace;
    background: #f0f0f0;
    padding: 2px 6px;
    border-radius: 3px;
    font-size: 0.85em;
  }}
  .buttons {{
    margin-top: 24px;
    text-align: center;
  }}
  .btn {{
    display: inline-block;
    padding: 12px 32px;
    border-radius: 6px;
    text-decoration: none;
    font-weight: 600;
    font-size: 1em;
    margin: 0 8px;
  }}
  .btn-approve {{
    background: #22c55e;
    color: #ffffff;
  }}
  .btn-deny {{
    background: #ef4444;
    color: #ffffff;
  }}
  .timestamp {{
    margin-top: 16px;
    font-size: 0.8em;
    color: #888;
  }}
  .hint {{
    margin-top: 8px;
    font-size: 0.8em;
    color: #999;
    font-style: italic;
  }}
  .footer {{
    margin-top: 20px;
    padding-top: 12px;
    border-top: 1px solid #e0e0e0;
    font-size: 0.8em;
    color: #888;
  }}
</style>
</head>
<body>
<div class="container">
  <h1>Permission Request</h1>
  <div class="field">
    <div class="field-label">Action</div>
    <div class="field-value"><strong>{action}</strong></div>
  </div>
  <div class="field">
    <div class="field-label">Description</div>
    <div class="field-value">{description}</div>
  </div>
  <div class="field">
    <div class="field-label">Request ID</div>
    <div class="field-value"><span class="request-id">{request_id}</span></div>
  </div>
  <div class="buttons">
    <a href="{approve_href}" class="btn btn-approve">Approve</a>
    <a href="{deny_href}" class="btn btn-deny">Deny</a>
  </div>
  <div class="hint">Clicking opens a pre-filled email — just hit Send.</div>
  <div class="hint">Or reply to this email with "Approved" or "Denied".</div>
  <div class="timestamp">Sent at {timestamp}</div>
</div>
<div class="footer">
  Sent by jcode ambient mode
</div>
</body>
</html>"#
    )
}

pub(super) fn markdown_to_html_email(markdown: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};

    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);

    let parser = Parser::new_ext(markdown, options);
    let mut html_content = String::new();
    html::push_html(&mut html_content, parser);

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<style>
  body {{
    font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
    color: #1a1a1a;
    line-height: 1.6;
    max-width: 640px;
    margin: 0 auto;
    padding: 20px;
    background: #f5f5f5;
  }}
  .container {{
    background: #ffffff;
    border-radius: 8px;
    padding: 24px 28px;
    border: 1px solid #e0e0e0;
  }}
  h1, h2, h3 {{
    color: #2d2d2d;
    margin-top: 1.2em;
    margin-bottom: 0.4em;
  }}
  h1 {{ font-size: 1.3em; border-bottom: 2px solid #6366f1; padding-bottom: 6px; }}
  h2 {{ font-size: 1.1em; }}
  strong {{ color: #111; }}
  ul, ol {{ padding-left: 1.4em; }}
  li {{ margin-bottom: 4px; }}
  code {{
    background: #f0f0f0;
    padding: 2px 5px;
    border-radius: 3px;
    font-size: 0.9em;
  }}
  pre {{
    background: #1e1e2e;
    color: #cdd6f4;
    padding: 12px 16px;
    border-radius: 6px;
    overflow-x: auto;
    font-size: 0.85em;
  }}
  pre code {{
    background: none;
    padding: 0;
    color: inherit;
  }}
  table {{
    border-collapse: collapse;
    width: 100%;
    margin: 1em 0;
  }}
  th, td {{
    border: 1px solid #ddd;
    padding: 6px 10px;
    text-align: left;
  }}
  th {{ background: #f8f8f8; font-weight: 600; }}
  .footer {{
    margin-top: 20px;
    padding-top: 12px;
    border-top: 1px solid #e0e0e0;
    font-size: 0.8em;
    color: #888;
  }}
</style>
</head>
<body>
<div class="container">
{html_content}
</div>
<div class="footer">
  Sent by jcode ambient mode
</div>
</body>
</html>"#
    )
}
