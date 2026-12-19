// Purpose: Read and validate the supported session fields from an owned bridge tab for private browser sign-in.
// Invariants: Close the temporary tab on completion, restrict copied fields and redact credential values from debug formatting.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/session.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: Browser Agent Bridge [runtime]
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/session.rs
// └── crates/jcode-base/src/provider/chatgpt_web_instance.rs
use super::*;

pub(super) const SIGN_IN_URL: &str = "https://chatgpt.com/";
/// ChatGPT session read from the user's main browser. Held only in memory.
pub struct ExportedSession {
    session_token: String,
    expires_unix: Option<i64>,
    cookies: Vec<(String, String)>,
}

impl std::fmt::Debug for ExportedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportedSession")
            .field("session_token", &"<redacted>")
            .field("expires_unix", &self.expires_unix)
            .field(
                "cookies",
                &self
                    .cookies
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Non-secret ChatGPT cookies copied alongside the session token so the
/// private browser uses the same workspace, region and device identity.
const COPIED_COOKIES: &[&str] = &[
    "oai-did",
    "_account",
    "_account_is_fedramp",
    "_account_residency_region",
];

/// Runs in a chatgpt.com page of the user's main browser. Returns the session
/// token and the copied cookies, or `signedIn: false`.
pub const EXPORT_SESSION_SCRIPT: &str = r#"return (async () => {
  if (location.hostname !== 'chatgpt.com') return { signedIn: false, reason: 'not chatgpt.com' };
  const response = await fetch('/api/auth/session', { credentials: 'include', cache: 'no-store' });
  if (!response.ok) return { signedIn: false, reason: 'session ' + response.status };
  const session = await response.json();
  if (!session || !session.user || typeof session.sessionToken !== 'string' || !session.sessionToken) {
    return { signedIn: false, reason: 'signed out' };
  }
  const names = ['oai-did', '_account', '_account_is_fedramp', '_account_residency_region'];
  const cookies = {};
  for (const part of document.cookie.split(';')) {
    const index = part.indexOf('=');
    const name = part.slice(0, index).trim();
    if (index > 0 && names.includes(name)) cookies[name] = part.slice(index + 1).trim();
  }
  return { signedIn: true, sessionToken: session.sessionToken, expires: session.expires || null, cookies };
})();"#;

impl ExportedSession {
    /// Parses [`EXPORT_SESSION_SCRIPT`] output.
    pub fn parse(value: &Value) -> Result<Self> {
        anyhow::ensure!(
            value.get("signedIn").and_then(Value::as_bool) == Some(true),
            "ChatGPT is not signed in in your main browser ({})",
            value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        );
        let session_token = value
            .get("sessionToken")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty() && token.len() < 64 * 1024)
            .context("Main browser returned no ChatGPT session token")?
            .to_string();
        anyhow::ensure!(
            session_token.chars().all(|c| c.is_ascii_graphic()),
            "Main browser returned a malformed ChatGPT session token"
        );
        let expires_unix = value
            .get("expires")
            .and_then(Value::as_str)
            .and_then(|expires| chrono::DateTime::parse_from_rfc3339(expires).ok())
            .map(|expires| expires.timestamp());
        let cookies = value
            .get("cookies")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(name, _)| COPIED_COOKIES.contains(&name.as_str()))
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
            .filter(|(_, value)| value.len() < 4096 && value.chars().all(|c| c.is_ascii_graphic()))
            .collect();
        Ok(Self {
            session_token,
            expires_unix,
            cookies,
        })
    }

    /// CDP `Storage.setCookies` entries. Long tokens are split like next-auth
    /// does (`...session-token.0`, `.1`, ...) to stay under cookie size limits.
    pub fn cdp_cookies(&self, now_unix: i64) -> Vec<Value> {
        const CHUNK: usize = 3800;
        let expires = self
            .expires_unix
            .filter(|expires| *expires > now_unix)
            .unwrap_or(now_unix + 30 * 24 * 60 * 60);
        let cookie = |name: String, value: &str, http_only: bool| {
            json!({
                "name": name, "value": value, "domain": ".chatgpt.com", "path": "/",
                "secure": true, "httpOnly": http_only, "sameSite": "Lax", "expires": expires
            })
        };
        let base = "__Secure-next-auth.session-token";
        let mut cookies: Vec<Value> = if self.session_token.len() <= CHUNK {
            vec![cookie(base.to_string(), &self.session_token, true)]
        } else {
            self.session_token
                .as_bytes()
                .chunks(CHUNK)
                .enumerate()
                .map(|(index, chunk)| {
                    // The token is ASCII (checked in `parse`).
                    cookie(
                        format!("{base}.{index}"),
                        std::str::from_utf8(chunk).unwrap_or_default(),
                        true,
                    )
                })
                .collect()
        };
        cookies.extend(
            self.cookies
                .iter()
                .map(|(name, value)| cookie(name.clone(), value, false)),
        );
        cookies
    }
}

/// Reads the ChatGPT session from the user's main browser through the
/// installed Browser Agent Bridge, in an owned background tab that is closed
/// again. Returns `Ok(None)` when no bridge is installed or connected.
pub async fn export_session_from_main_browser() -> Result<Option<ExportedSession>> {
    let binary = crate::browser::browser_binary_path();
    if !binary.is_file() {
        return Ok(None);
    }
    let bridge = |action: &'static str, params: Value| {
        let binary = binary.clone();
        async move {
            let output = tokio::time::timeout(
                Duration::from_secs(45),
                jcode_env::tokio_command(&binary)
                    .arg(action)
                    .arg(params.to_string())
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .with_context(|| format!("Browser bridge {action} timed out"))??;
            if !output.status.success() {
                // Only the last stderr line: never echo page content.
                let stderr = String::from_utf8_lossy(&output.stderr);
                let detail = stderr
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty() && !line.contains(": weak version `"))
                    .unwrap_or("failed")
                    .trim()
                    .to_string();
                anyhow::bail!("Browser bridge {action}: {detail}");
            }
            serde_json::from_slice::<Value>(&output.stdout)
                .with_context(|| format!("Browser bridge {action} returned invalid JSON"))
        }
    };
    let Ok(ping) = bridge("ping", json!({})).await else {
        return Ok(None);
    };
    if ping.get("pong").is_none() {
        return Ok(None);
    }
    let source = bridge("getActiveTab", json!({})).await?;
    let source_tab = source
        .get("tabId")
        .and_then(Value::as_u64)
        .context("Browser bridge did not return an active tab")?;
    let fork_name = format!("jcode-chatgpt-auth-{}", uuid::Uuid::new_v4());
    let result = async {
        let fork = bridge(
            "fork",
            json!({"tabId": source_tab, "paths": [{"name": fork_name}]}),
        )
        .await?;
        let tab_id = fork
            .pointer("/forks/0/tabId")
            .and_then(Value::as_u64)
            .context("Browser bridge did not return the owned tab")?;
        bridge(
            "navigate",
            json!({"tabId": tab_id, "url": SIGN_IN_URL, "wait": true}),
        )
        .await?;
        // A fresh tab can briefly reject evaluation (CSP fallback race).
        let mut last_error = None;
        for _ in 0..20 {
            match bridge(
                "evaluate",
                json!({"tabId": tab_id, "script": EXPORT_SESSION_SCRIPT}),
            )
            .await
            {
                Ok(value) => {
                    return ExportedSession::parse(value.get("result").unwrap_or(&Value::Null));
                }
                Err(error) => last_error = Some(error),
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("Browser bridge evaluate failed")))
    }
    .await;
    let closed = bridge("killFork", json!({"fork": fork_name})).await;
    if let Err(error) = closed {
        crate::logging::warn(&format!(
            "Failed to close the ChatGPT auth tab in the main browser: {error:#}"
        ));
    }
    result.map(Some)
}

/// Copies the main browser's ChatGPT session into the private instance.
pub async fn import_session(instance: &Instance, session: &ExportedSession) -> Result<()> {
    instance
        .cdp
        .send(
            "Storage.setCookies",
            json!({"cookies": session.cdp_cookies(chrono::Utc::now().timestamp())}),
            None,
        )
        .await
        .context("Failed to copy the ChatGPT session into jcode's private browser")?;
    Ok(())
}
