//! Purpose: Read configured admin credentials and fetch gateway status and AWS host details.
//! Invariants: Missing token files are optional. Transport and gateway failures remain visible to the caller.
//! Outbound module/file tree:
//! crates/jcode-serverless-tui/src/sources.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── external: anyhow [runtime]
//! ├── external: aws [runtime]
//! ├── external: curl [runtime]
//! ├── external: serde_json [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless-tui/src/sources.rs
//! ├── crates/jcode-serverless-tui/src/cost.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/runtime.rs
//! ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
//! └── crates/jcode-serverless-tui/src/transcript.rs
use super::*;

pub fn load_admin_token() -> Result<Option<String>> {
    match jcode_env::var("JCODE_ADMIN_TOKEN") {
        Ok(tok) if !tok.trim().is_empty() => return Ok(Some(tok.trim().to_string())),
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(error) => return Err(error).context("read JCODE_ADMIN_TOKEN"),
    }
    let Some(home) = jcode_env::var_os("HOME") else {
        return Ok(None);
    };
    let env_path = std::path::PathBuf::from(home).join(".config/jcode/serverless-admin.env");
    let raw = match std::fs::read_to_string(&env_path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("read {}", env_path.display())),
    };
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("JCODE_ADMIN_TOKEN=") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Ok(Some(val.to_string()));
            }
        }
    }
    Ok(None)
}
