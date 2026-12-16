// Purpose: Map login operations to CLI flags and interpret JSON responses and process errors.
// Invariants: Only a recognized completed login may include a legacy validation report. Diagnostics exclude raw process output.
// Outbound module/file tree:
// crates/jcode-sdk/src/auth/response.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/auth/response.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/auth/callback.rs
// ├── crates/jcode-sdk/src/auth/login.rs
// └── crates/jcode-sdk/src/auth/tests.rs
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Begin,
    Callback,
    Code,
    Complete,
    Cancel,
}
impl Operation {
    pub(super) fn flag(self) -> &'static str {
        match self {
            Self::Begin => "--print-auth-url",
            Self::Callback => "--callback-url",
            Self::Code => "--auth-code",
            Self::Complete => "--complete",
            Self::Cancel => "--cancel",
        }
    }
}

pub(super) fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidOption, message)
}
pub(super) fn failed(message: &'static str) -> Error {
    Error::new(ErrorKind::Transport, message)
}
pub(super) fn cancelled() -> Error {
    failed("Login cancelled. Already issued credentials are not revoked.")
}

pub(super) fn parse_login_response(
    bytes: &[u8],
    operation: Operation,
) -> Result<serde_json::Value> {
    if let Ok(value) = serde_json::from_slice(bytes) {
        return Ok(value);
    }
    // Older CLIs append a human auth-test report after the authenticated JSON
    // line. Recover only this known completion shape, never search arbitrary
    // child output for a success object or expose the trailing report.
    if matches!(
        operation,
        Operation::Callback | Operation::Code | Operation::Complete
    ) && let Some(newline) = bytes.iter().position(|byte| *byte == b'\n')
        && bytes[newline + 1..].starts_with(b"=== auth-test: ")
        && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes[..newline])
        && value["status"] == "authenticated"
    {
        return Ok(value);
    }
    Err(failed("Invalid login response. Update Jcode and retry."))
}

// Only fixed diagnostic messages cross the SDK boundary. Raw child output,
// provider descriptions and callback query values stay private.
pub(super) fn login_process_failure(stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr);
    let message = if text.contains("OAuth state mismatch") {
        "OAuth state mismatch. Start a new sign-in and use its latest callback URL."
    } else if text.contains("login state expired") {
        "The pending sign-in expired. Start a new sign-in."
    } else if text.contains("No pending") && text.contains("login state") {
        "The pending sign-in could not be found. Start a new sign-in."
    } else if text.contains("Token exchange failed") {
        "The provider rejected the authorization code during token exchange. Start a new sign-in."
    } else if text.contains("unexpected argument") || text.contains("unrecognized option") {
        "The installed Jcode executable does not support this login protocol. Update Jcode and retry."
    } else if text.contains("Permission denied") {
        "Jcode could not access its private login storage. Check local file permissions and retry."
    } else if text.contains("error sending request") || text.contains("dns error") {
        "Could not reach the authentication server. Check your connection and retry."
    } else {
        "The Jcode login process failed before completing authentication. Start a new sign-in or check your Jcode installation."
    };
    failed(message)
}
