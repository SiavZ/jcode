// Purpose: Redeem eligible earned Fable resets for the selected Claude account.
// Invariants: Serialize by account and organization and persist a pending marker before the claim.
// Outbound module/file tree:
// crates/jcode-base/src/usage/anthropic_fable_reset.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/anthropic_fable_reset/tests.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── external: Claude OAuth API [runtime]
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/anthropic_fable_reset.rs
// ├── crates/jcode-base/src/usage.rs
// └── crates/jcode-base/src/usage/anthropic_fable_reset/tests.rs
//! Fable earned resets using Claude Code 2.1.322's `cedar_ember` contract.
//! See docs/anthropic-fable-resets.md for primary-source evidence.

use super::anthropic_reset::{authorize, fresh_access_token, get_json, reset_client};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;

const BASE: &str = "https://api.anthropic.com";
const STATUS: &str = "/api/oauth/usage?cedar_ember=1&skip_spend=1";

// Sorted field order preserves the legacy JSON map's wire bytes.
#[derive(Serialize)]
struct ResetRequest<'a> {
    grant_id: &'a str,
    program: &'static str,
    request_id: &'a str,
}

struct InvalidateOnDrop<'a>(&'a str);

impl Drop for InvalidateOnDrop<'_> {
    fn drop(&mut self) {
        super::anthropic_reset::invalidate_anthropic_usage_reset_state(Some(self.0));
    }
}

#[derive(Debug, Deserialize)]
struct Status {
    eligible: bool,
    at_limit: bool,
    exhausted: Vec<String>,
    grants: Vec<Grant>,
}

#[derive(Debug, Deserialize)]
struct Grant {
    id: String,
    resets_left: u64,
    starts_at: Option<String>,
    ends_at: Option<String>,
    clears: Vec<String>,
    paused: bool,
    usable_now: bool,
    gives_back_weekly: bool,
    blocking: Vec<String>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn eligible_grant(status: &Status, now: chrono::DateTime<chrono::Utc>) -> Option<&Grant> {
    if !status.eligible
        || !status.at_limit
        || !status
            .exhausted
            .iter()
            .any(|limit| matches!(limit.as_str(), "seven_day" | "seven_day_overage_included"))
    {
        return None;
    }
    status.grants.iter().find(|grant| {
        grant.gives_back_weekly && valid_id(&grant.id) && grant.resets_left > 0
            && !grant.paused && grant.usable_now && grant.blocking.is_empty()
            && grant.starts_at.as_deref().is_none_or(|at| {
                chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| at <= now)
            })
            && grant.ends_at.as_deref().is_some_and(|at| {
                chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| at > now)
            })
            // Do not spend a Fable grant against an unrelated model's limit.
            && status.exhausted.iter().all(|limit| {
                matches!(limit.as_str(), "five_hour" | "seven_day" | "seven_day_overage_included")
                    && (grant.clears.contains(limit) || limit == "seven_day")
            })
    })
}

fn profile_identity(profile: &serde_json::Value) -> Result<(String, String)> {
    let extract = |path| {
        profile
            .pointer(path)
            .and_then(|v| v.as_str())
            .filter(|id| {
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .map(str::to_owned)
            .context("Claude reset profile has no verified account/organization identity")
    };
    Ok((extract("/account/uuid")?, extract("/organization/uuid")?))
}

async fn status(client: &reqwest::Client, base: &str, token: &str) -> Result<Option<Status>> {
    let value = get_json(client, &format!("{base}{STATUS}"), token).await?;
    let Some(block) = value.get("cedar_ember") else {
        return Ok(None);
    };
    // Missing or malformed fields are unknown, not permission to spend.
    Ok(match serde_json::from_value(block.clone()) {
        Ok(status) => Some(status),
        Err(error) => {
            crate::logging::warn(&format!(
                "Ignoring malformed Fable reset eligibility: {error}"
            ));
            None
        }
    })
}

/// Redeem an earned Fable grant only after fresh, account-bound exhaustion checks.
/// A cross-process account lock serializes claims. A durable pre-POST marker
/// suppresses repeat spending after timeout, cancellation, process death, malformed
/// results, or an unconfirmed reset. Never falls back from an explicit account.
/// `None` is deliberately unsupported: background retry must pin a named login.
/// This never purchases usage credits or redeems the `juniper_tide` program.
pub(crate) async fn auto_reset_fable_usage(account_label: Option<String>) -> Result<bool> {
    if !crate::config::Config::load()
        .provider
        .anthropic_auto_fable_reset
    {
        return Ok(false);
    }
    let Some(label) = account_label else {
        return Ok(false);
    };
    let token = fresh_access_token(Some(&label)).await?;
    let client = reset_client()?;
    redeem(
        &client,
        BASE,
        &token,
        &label,
        &crate::storage::jcode_dir()?.join("fable-resets"),
    )
    .await
}

async fn redeem(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    label: &str,
    root: &std::path::Path,
) -> Result<bool> {
    // The profile and usage requests use the exact same pinned token.
    let profile = get_json(client, &format!("{base}/api/oauth/profile"), token).await?;
    let (account, organization) = profile_identity(&profile)?;
    std::fs::create_dir_all(root)?;
    let key = hex::encode(Sha256::digest(
        format!("{account}:{organization}").as_bytes(),
    ));
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(format!("{key}.lock")))?;
    // Wait asynchronously for another agent rather than triggering failover
    // while its claim is in flight. Errors are not mistaken for contention.
    let started = std::time::Instant::now();
    let mut waited = false;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                waited = true;
                if started.elapsed() >= std::time::Duration::from_secs(90) {
                    return Ok(false);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    let Some(before) = status(client, base, token).await? else {
        return Ok(false);
    };
    // A concurrent claimant cleared the quota. Retry is safe without spending
    // anything or erasing its possibly uncertain durable journal.
    if waited && !before.at_limit && before.exhausted.is_empty() {
        super::anthropic_reset::invalidate_anthropic_usage_reset_state(Some(label));
        return Ok(true);
    }
    let marker = root.join(format!("{key}.pending"));
    // Even a fresh "not limited" response cannot prove whether an earlier
    // uncertain grant was spent. Keep its marker for explicit reconciliation.
    if marker.exists() {
        return Ok(false);
    }
    let Some(grant) = eligible_grant(&before, chrono::Utc::now()) else {
        return Ok(false);
    };
    let grant_id = grant.id.clone();
    let request_id = uuid::Uuid::new_v4().to_string();
    let mut journal = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&marker)?;
    journal.write_all(
        serde_json::to_string(&serde_json::json!({
            "program": "cedar_ember", "grant_id": grant_id, "request_id": request_id,
            "created_at": chrono::Utc::now().to_rfc3339()
        }))?
        .as_bytes(),
    )?;
    journal.sync_all()?;
    // Persist the directory entry before a non-refundable mutation.
    #[cfg(unix)]
    std::fs::File::open(root)?.sync_all()?;
    let _invalidate = InvalidateOnDrop(label);
    let response = authorize(client.post(format!("{base}/api/organizations/{organization}/reset_rate_limits")), token)
        .json(&ResetRequest { grant_id: &grant_id, program: "cedar_ember", request_id: &request_id })
        .send().await.context("Fable reset outcome uncertain. Pending marker retained; check Claude Usage before reconciliation.")?;
    anyhow::ensure!(
        response.status().is_success(),
        "Fable reset outcome uncertain (HTTP {}), pending marker retained",
        response.status().as_u16()
    );
    #[derive(Deserialize)]
    struct Claim {
        result: String,
        cleared: Vec<String>,
    }
    let claim: Claim = response
        .json()
        .await
        .context("Unrecognized Fable reset result; pending marker retained")?;
    if claim.result != "reset"
        || !before
            .exhausted
            .iter()
            .all(|limit| limit == "seven_day" || claim.cleared.contains(limit))
    {
        return Ok(false);
    }
    let Some(after) = status(client, base, token).await? else {
        return Ok(false);
    };
    if after.at_limit || !after.exhausted.is_empty() {
        return Ok(false);
    }
    // Only a confirmed successful claim plus fresh clear quota permits another
    // future automatic spend. Unknown outcomes remain suppressed across restarts.
    std::fs::remove_file(&marker)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
