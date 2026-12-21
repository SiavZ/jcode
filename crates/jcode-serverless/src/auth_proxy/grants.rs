// Purpose: Issue and verify expiring grants bound to one tenant and provider.
// Invariants: Check the signed payload before returning parsed identities and reject expired grants.
// Outbound module/file tree:
// crates/jcode-serverless/src/auth_proxy/grants.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/auth_proxy/grants.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/auth_proxy/oauth.rs
// ├── crates/jcode-serverless/src/auth_proxy/routing.rs
// ├── crates/jcode-serverless/src/bin/jcode-auth-proxy.rs
// ├── crates/jcode-serverless/src/bin/jcode-serverless-gateway.rs
// └── crates/jcode-serverless/src/gateway/idle.rs
use super::*;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Signs and verifies short-lived grants bound to `(tenant_id, provider, exp)`.
#[derive(Clone)]
pub struct TenantGrantSigner {
    signing_key: SecretString,
}

impl TenantGrantSigner {
    pub fn new(signing_key: SecretString) -> Self {
        Self { signing_key }
    }

    fn mac_hex(&self, payload: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.signing_key.expose().as_bytes());
        hasher.update(b":");
        hasher.update(payload.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn issue(&self, tenant_id: &TenantId, provider: &str, ttl_s: u64) -> SecretString {
        let exp = now_unix_s().saturating_add(ttl_s);
        let payload = format!("{}:{}:{}", tenant_id.as_key(), provider, exp);
        let sig = self.mac_hex(&payload);
        SecretString::new(format!("{payload}.{sig}"))
    }

    /// Verify a grant token and return `(tenant_key, provider)`.
    pub fn verify(&self, token: &str) -> Result<(String, String)> {
        self.verify_with_expiry(token)
            .map(|(tenant, provider, _)| (tenant, provider))
    }

    pub(crate) fn verify_with_expiry(&self, token: &str) -> Result<(String, String, u64)> {
        let Some((payload, sig)) = token.rsplit_once('.') else {
            bail!("malformed tenant grant");
        };
        let expected = self.mac_hex(payload);
        if !ct_eq(sig.as_bytes(), expected.as_bytes()) {
            bail!("invalid tenant grant signature");
        }
        let mut parts = payload.splitn(3, ':');
        let tenant = parts.next().context("missing tenant")?;
        let provider = parts.next().context("missing provider")?;
        let exp: u64 = parts
            .next()
            .context("missing expiry")?
            .parse()
            .context("invalid expiry")?;
        if now_unix_s() > exp {
            bail!("tenant grant expired");
        }
        Ok((tenant.to_string(), provider.to_string(), exp))
    }
}
