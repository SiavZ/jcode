// Purpose: Print the auth prompt and the success result as JSON or text.
// Invariants: JSON mode prints one object on stdout. The resume command always names the provider.
// Outbound module/file tree:
// src/cli/login/scriptable/output.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── src/cli/login/scriptable.rs
use super::*;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
struct ScriptableAuthPrompt {
    status: &'static str,
    provider: String,
    auth_url: String,
    input_kind: String,
    pending_path: String,
    user_code: Option<String>,
    expires_at_ms: i64,
    resume_command: String,
}

#[derive(Debug, Clone, Serialize)]
pub(in crate::cli::login) struct ScriptableAuthSuccess {
    pub(in crate::cli::login) status: &'static str,
    pub(in crate::cli::login) provider: String,
    pub(in crate::cli::login) account_label: Option<String>,
    pub(in crate::cli::login) credentials_path: Option<String>,
    pub(in crate::cli::login) email: Option<String>,
}

// Single caller; the fields map 1:1 onto the emitted prompt payload.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_scriptable_auth_prompt(
    provider: &str,
    auth_url: &str,
    input_kind: &str,
    pending_path: &Path,
    user_code: Option<&str>,
    expires_at_ms: i64,
    json: bool,
    flow_id: Option<&str>,
) -> Result<()> {
    let resume_command = scriptable_resume_command(provider, input_kind, flow_id);
    let prompt = ScriptableAuthPrompt {
        status: "pending",
        provider: provider.to_string(),
        auth_url: auth_url.to_string(),
        input_kind: input_kind.to_string(),
        pending_path: pending_path.display().to_string(),
        user_code: user_code.map(str::to_string),
        expires_at_ms,
        resume_command: resume_command.clone(),
    };
    if json {
        println!("{}", serde_json::to_string(&prompt)?);
    } else {
        println!("{}", auth_url);
        if let Some(user_code) = user_code {
            eprintln!("User code: {}", user_code);
        }
        eprintln!("Auth URL printed to stdout.");
        eprintln!("Complete this login later with `{}`.", resume_command);
        eprintln!(
            "This pending login expires at {} ms since epoch.",
            expires_at_ms
        );
        eprintln!("Pending login state saved at {}", pending_path.display());
    }
    Ok(())
}

pub(in crate::cli::login) fn scriptable_resume_command(
    provider: &str,
    input_kind: &str,
    flow_id: Option<&str>,
) -> String {
    let provider = match flow_id {
        Some(flow_id) => format!("{provider} --flow-id {flow_id}"),
        None => provider.to_string(),
    };
    match input_kind {
        "callback_url" => {
            format!(
                "jcode login --provider {} --callback-url '<url-or-query>'",
                provider
            )
        }
        "auth_code" => format!("jcode login --provider {} --auth-code '<code>'", provider),
        "complete" => format!("jcode login --provider {} --complete", provider),
        _ => format!(
            "jcode login --provider {} --callback-url '<url>'  # or --auth-code '<code>'",
            provider
        ),
    }
}

pub(in crate::cli::login) fn emit_scriptable_auth_success(
    json: bool,
    success: ScriptableAuthSuccess,
) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(&success)?);
    }
    Ok(())
}
