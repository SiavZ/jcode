// Purpose: Request an Azure bearer token for the scope supplied by the caller.
// Invariants: Pass a single scope to DeveloperToolsCredential and propagate credential creation and token errors.
// Outbound module/file tree:
// crates/jcode-azure-auth/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: azure_core [runtime]
// └── external: azure_identity [runtime]
// Inbound consuming file tree:
// crates/jcode-azure-auth/src/lib.rs
// └── crates/jcode-base/src/auth/azure.rs
#![deny(unsafe_code)]
use anyhow::Result;
use azure_core::credentials::TokenCredential;

pub async fn get_bearer_token(scope: &str) -> Result<String> {
    let credential = azure_identity::DeveloperToolsCredential::new(None)?;
    let token = credential.get_token(&[scope], None).await?;
    Ok(token.token.secret().to_string())
}
