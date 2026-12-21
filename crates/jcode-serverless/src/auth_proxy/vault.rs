// Purpose: Define tenant vault state, import formats and validation of routing and OAuth slots.
// Invariants: Bind each route to its credential slot, require valid OAuth metadata and zeroize dropped refresh tokens.
// Outbound module/file tree:
// crates/jcode-serverless/src/auth_proxy/vault.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: serde [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: zeroize [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/auth_proxy/vault.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/auth_proxy/oauth.rs
// ├── crates/jcode-serverless/src/auth_proxy/persistence.rs
// ├── crates/jcode-serverless/src/auth_proxy/persistence_tests.rs
// └── crates/jcode-serverless/src/auth_proxy/routing.rs
use super::*;
use jcode_provider_core::VaultRoutingManifest;
use sha2::{Digest, Sha256};

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OAuthCredential {
    pub(super) provider: String,
    pub(super) refresh_token: String,
    pub(super) expires_at_unix_ms: u64,
    #[serde(default)]
    pub(super) account_id: Option<String>,
    #[serde(default)]
    pub(super) id_token: Option<String>,
    #[serde(skip)]
    pub(super) rejected: bool,
    #[serde(skip)]
    pub(super) retry_after_unix_ms: u64,
}

impl Drop for OAuthCredential {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.refresh_token.zeroize();
    }
}

impl OAuthCredential {
    pub(super) fn refresh_fingerprint(&self) -> String {
        hex::encode(Sha256::digest(self.refresh_token.as_bytes()))
    }
}

pub(super) fn validate_oauth(
    oauth: &HashMap<String, OAuthCredential>,
    credentials: &HashMap<String, String>,
) -> Result<()> {
    for (slot, credential) in oauth {
        anyhow::ensure!(
            credentials.contains_key(slot),
            "OAuth slot missing credential"
        );
        anyhow::ensure!(
            matches!(credential.provider.as_str(), "anthropic" | "openai"),
            "unsupported OAuth provider"
        );
        anyhow::ensure!(
            slot.split('#').next() == Some(credential.provider.as_str()),
            "OAuth provider mismatch"
        );
        anyhow::ensure!(
            !credential.refresh_token.trim().is_empty(),
            "empty refresh token"
        );
        anyhow::ensure!(credential.expires_at_unix_ms > 0, "missing OAuth expiry");
    }
    Ok(())
}

#[derive(Default, Clone)]
pub(super) struct VaultState {
    pub secrets: HashMap<(String, String), SecretString>,
    pub routing: HashMap<String, VaultRoutingManifest>,
    pub revisions: HashMap<String, u64>,
    pub oauth: HashMap<(String, String), OAuthCredential>,
    pub import_origins: HashMap<(String, String), (String, String)>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
pub(super) enum VaultImport {
    Snapshot {
        credentials: HashMap<String, String>,
        routing: VaultRoutingManifest,
        #[serde(default)]
        oauth_credentials: HashMap<String, OAuthCredential>,
    },
    Legacy(HashMap<String, String>),
}

pub(super) fn validate_manifest(
    manifest: &VaultRoutingManifest,
    credentials: &HashMap<String, String>,
) -> Result<()> {
    validate_routes(manifest)?;
    anyhow::ensure!(
        manifest.routes.len() == credentials.len(),
        "routing snapshot must describe every credential"
    );
    for route in &manifest.routes {
        anyhow::ensure!(
            credentials
                .get(&route.slot)
                .is_some_and(|s| !s.trim().is_empty()),
            "routing credential missing"
        );
    }
    Ok(())
}

pub(crate) fn validate_routes(manifest: &VaultRoutingManifest) -> Result<()> {
    anyhow::ensure!(
        manifest.version == 1,
        "unsupported vault routing policy version"
    );
    let mut slots = std::collections::HashSet::new();
    for route in &manifest.routes {
        anyhow::ensure!(slots.insert(&route.slot), "duplicate routing slot");
        anyhow::ensure!(
            !route.account_key.trim().is_empty(),
            "missing routing identity"
        );
        anyhow::ensure!(
            route.slot.split('#').next() == Some(route.provider.as_str()),
            "routing provider mismatch"
        );
        anyhow::ensure!(
            !route.provider.is_empty() && !route.provider.contains(['#', ':', '/', '\\']),
            "invalid routing provider"
        );
    }
    Ok(())
}
