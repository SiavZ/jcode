//! Purpose: retain approved Claude sources and share saved-grant rotations by record ID.
use super::*;
use crate::auth::external::ExternalAuthSource;
use crate::auth::oauth::OAuthTokens;
use std::collections::{BTreeMap, BTreeSet};

const FILE: &str = "claude-external-refresh.json";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Claude(ExternalClaudeAuthSource),
    Other(ExternalAuthSource),
    Native,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Rotation {
    #[serde(flatten)]
    tokens: OAuthTokens,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_pin: Option<jcode_provider_core::AccountPin>,
}

// Foreign stores stay read-only. A matched saved record is the token authority.
#[derive(Clone)]
pub struct ExternalClaudeRefreshSource {
    source: Source,
    key: String,
    original: ClaudeCredentials,
    saved_pin: Option<jcode_provider_core::AccountPin>,
}

fn path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(FILE))
}

fn rotations() -> Result<BTreeMap<String, Rotation>> {
    let path = path()?;
    if !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    crate::storage::harden_secret_file_permissions(&path);
    // Deserialize errors can contain credential values.
    crate::storage::read_json(&path)
        .map_err(|_| anyhow::anyhow!("Could not read refreshed external Claude credentials"))
}

pub(super) fn fingerprint(parts: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part);
    }
    hex::encode(digest.finalize())
}

impl Source {
    fn id(self) -> &'static str {
        match self {
            Self::Claude(source) => source.source_id(),
            Self::Other(source) => source.source_id(),
            Self::Native => CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID,
        }
    }

    fn path(self) -> Result<PathBuf> {
        match self {
            Self::Claude(source) => source.path(),
            Self::Other(source) => source.path(),
            Self::Native => Ok(PathBuf::from(CLAUDE_CODE_OAUTH_TOKEN_ENV)),
        }
    }

    fn credentials_matching(
        self,
        matches: impl Fn(&ClaudeCredentials) -> bool,
    ) -> Result<ClaudeCredentials> {
        use crate::config::Config;
        let path = self.path()?;
        let allowed = if self == Self::Native {
            native_source_allowed()
        } else {
            Config::external_auth_source_allowed_for_path(self.id(), &path)
                || matches!(self, Self::Claude(ExternalClaudeAuthSource::OpenCode))
                    && Config::external_auth_source_allowed_for_path(
                        crate::auth::external::OPENCODE_AUTH_JSON_SOURCE_ID,
                        &path,
                    )
                || matches!(self, Self::Other(ExternalAuthSource::OpenCode))
                    && Config::external_auth_source_allowed_for_path(OPENCODE_AUTH_SOURCE_ID, &path)
        };
        anyhow::ensure!(
            allowed,
            "Claude external login approval changed; refresh was not saved"
        );
        let current = match self {
            Self::Claude(ExternalClaudeAuthSource::ClaudeCode) => {
                Some(load_claude_code_credentials()?).filter(&matches)
            }
            Self::Native => load_claude_code_env_credentials().filter(&matches),
            Self::Claude(ExternalClaudeAuthSource::OpenCode) | Self::Other(_) => {
                let source = match self {
                    Self::Other(source) => source,
                    _ => ExternalAuthSource::OpenCode,
                };
                let credentials =
                    |tokens: crate::auth::external::ExternalOAuthTokens| ClaudeCredentials {
                        access_token: tokens.access_token,
                        refresh_token: tokens.refresh_token,
                        expires_at: tokens.expires_at,
                        scopes: Vec::new(),
                        subscription_type: None,
                    };
                crate::auth::external::find_approved_anthropic_oauth_tokens(source, |tokens| {
                    matches(&credentials(tokens.clone()))
                })
                .map(credentials)
            }
        };
        current.context("Claude external login changed; refresh was not saved")
    }

    fn validate(self, original: &ClaudeCredentials) -> Result<()> {
        self.credentials_matching(|current| {
            current.access_token == original.access_token
                && current.refresh_token == original.refresh_token
        })
        .map(|_| ())
    }
}

fn primary_pin(
    auth: &JcodeAuthFile,
    key: &str,
    original: &ClaudeCredentials,
) -> Result<Option<jcode_provider_core::AccountPin>> {
    super::saved_grants::check_source_binding(auth, key, &original.refresh_token)?;
    let source = auth.source_bindings.get(key);
    let grant = if original.refresh_token.is_empty() {
        None
    } else {
        auth.source_bindings
            .get(&grant_key(&original.refresh_token)?)
    };
    if let (Some(source), Some(grant)) = (source, grant) {
        anyhow::ensure!(
            source.record_id == grant.record_id,
            "Claude source bindings conflict"
        );
    }
    Ok(source.or(grant).cloned())
}

fn admission_bindings(
    key: &str,
    original: &ClaudeCredentials,
    pin: &jcode_provider_core::AccountPin,
    admitted_refresh: &str,
) -> Result<source_store::Bindings> {
    let mut bindings = source_store::Bindings::from([(key.to_owned(), pin.clone())]);
    for refresh in [&original.refresh_token, admitted_refresh] {
        if !refresh.is_empty() {
            bindings.insert(grant_key(refresh)?, pin.clone());
        }
    }
    Ok(bindings)
}

pub(super) fn resolve(
    source: Source,
    mut credentials: ClaudeCredentials,
) -> Result<(ClaudeCredentials, ClaudeRefreshSource)> {
    let key = source_key(source, &credentials)?;
    let original = credentials.clone();
    source.validate(&original)?;
    let (home, _home_pin) = crate::storage::pin_jcode_dir()?;
    let _account_lock = crate::auth::account_store::lock_store(&home, "auth.json")?;
    let auth = load_auth_file()?;
    let primary = |pin| -> Result<_> {
        let saved = crate::auth::account_pins::load_claude(&pin)?.0;
        Ok((
            saved,
            ClaudeRefreshSource::External(ExternalClaudeRefreshSource {
                source,
                key: key.clone(),
                original: original.clone(),
                saved_pin: Some(pin),
            }),
        ))
    };
    if let Some(pin) = primary_pin(&auth, &key, &original)? {
        return primary(pin);
    }
    let _overlay_lock = crate::auth::account_store::lock_store(&home, FILE)?;
    let mut all = rotations()?;
    let stored = all.get(&key).cloned();
    if let Some(Rotation {
        tokens,
        saved_pin: Some(_),
    }) = &stored
    {
        anyhow::ensure!(
            !tokens.access_token.is_empty() && !tokens.refresh_token.is_empty(),
            "Stored external Claude rotation is invalid"
        );
        credentials.access_token = tokens.access_token.clone();
        credentials.refresh_token = tokens.refresh_token.clone();
        credentials.expires_at = tokens.expires_at;
        if !tokens.scopes.is_empty() {
            credentials.scopes = tokens.scopes.clone();
        }
    } else if !original.refresh_token.is_empty() {
        migrate_grant(source, &original.refresh_token, &mut all)?;
        follow_grant(&mut credentials, &all)?;
        // An intermediate grant whose verified chain reaches an admitted grant shares its record.
        if let Some(pin) = primary_pin(&auth, &key, &credentials)? {
            return primary(pin);
        }
    }
    let saved_pin = match stored
        .as_ref()
        .and_then(|rotation| rotation.saved_pin.clone())
    {
        Some(pin) => Some(pin),
        None => {
            let accounts = list_accounts()?;
            let mut matching = accounts.iter().filter(|account| {
                token_matches(&credentials, &account.access, &account.refresh)
                    || token_matches(&original, &account.access, &account.refresh)
            });
            let account = matching.next();
            anyhow::ensure!(
                matching.next().is_none(),
                "Claude external saved grant is ambiguous"
            );
            account
                .map(|account| crate::auth::account_pins::claude_pin(&account.label))
                .transpose()?
        }
    };
    if let Some(pin) = &saved_pin {
        anyhow::ensure!(
            pin.record_id
                .as_deref()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()),
            "Claude external saved binding requires a record UUID"
        );
        source.validate(&original)?;
        let saved = crate::auth::account_pins::load_claude(pin)?.0;
        if credentials.refresh_token == original.refresh_token
            || saved.refresh_token != original.refresh_token
        {
            credentials = saved;
        }
    }
    Ok((
        credentials,
        ClaudeRefreshSource::External(ExternalClaudeRefreshSource {
            source,
            key,
            original,
            saved_pin,
        }),
    ))
}

pub(super) fn grant_key(refresh_token: &str) -> Result<String> {
    anyhow::ensure!(
        !refresh_token.is_empty(),
        "No refresh token available for approved Claude source"
    );
    let home = std::fs::canonicalize(crate::storage::jcode_dir()?)?;
    Ok(format!(
        "claude-grant:{}",
        fingerprint(&[
            home.as_os_str().as_encoded_bytes(),
            b"claude",
            refresh_token.as_bytes(),
        ])
    ))
}

pub(in crate::auth) fn grant_flight_key(refresh_token: &str) -> Result<String> {
    Ok(format!("claude-external:{}", grant_key(refresh_token)?))
}

fn follow_grant(
    credentials: &mut ClaudeCredentials,
    stored: &BTreeMap<String, Rotation>,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    loop {
        let key = grant_key(&credentials.refresh_token)?;
        let Some(entry) = stored.get(&key) else {
            return Ok(());
        };
        anyhow::ensure!(
            seen.insert(key),
            "Claude external grant lineage contains a cycle"
        );
        anyhow::ensure!(
            entry.saved_pin.is_none()
                && !entry.tokens.access_token.is_empty()
                && !entry.tokens.refresh_token.is_empty(),
            "Stored external Claude grant rotation is invalid"
        );
        let same_grant = credentials.refresh_token == entry.tokens.refresh_token;
        credentials.access_token = entry.tokens.access_token.clone();
        credentials.refresh_token = entry.tokens.refresh_token.clone();
        credentials.expires_at = entry.tokens.expires_at;
        if !entry.tokens.scopes.is_empty() {
            credentials.scopes = entry.tokens.scopes.clone();
        }
        if same_grant {
            return Ok(());
        }
    }
}

fn migrate_grant(
    current_source: Source,
    refresh: &str,
    stored: &mut BTreeMap<String, Rotation>,
) -> Result<()> {
    let key = grant_key(refresh)?;
    if stored.contains_key(&key)
        || !stored
            .iter()
            .any(|(key, entry)| !key.starts_with("claude-grant:") && entry.saved_pin.is_none())
    {
        return Ok(());
    }
    let mut successor: Option<OAuthTokens> = None;
    for source in std::iter::once(current_source).chain(sources()) {
        let mut seen = BTreeSet::new();
        while let Ok(original) = source.credentials_matching(|original| {
            original.refresh_token == refresh
                && source_key(source, original).is_ok_and(|key| {
                    !seen.contains(&key)
                        && stored
                            .get(&key)
                            .is_some_and(|entry| entry.saved_pin.is_none())
                })
        }) {
            let proof_key = source_key(source, &original)?;
            seen.insert(proof_key.clone());
            let tokens = &stored
                .get(&proof_key)
                .context("Claude legacy proof disappeared")?
                .tokens;
            if let Some(previous) = &successor {
                anyhow::ensure!(
                    previous.access_token == tokens.access_token
                        && previous.refresh_token == tokens.refresh_token,
                    "Claude legacy rotations conflict; sign in again"
                );
            }
            source.validate(&original)?;
            successor = Some(tokens.clone());
        }
    }
    if let Some(tokens) = successor {
        anyhow::ensure!(
            !tokens.access_token.is_empty() && !tokens.refresh_token.is_empty(),
            "Stored external Claude rotation is invalid"
        );
        stored.insert(
            key,
            Rotation {
                tokens,
                saved_pin: None,
            },
        );
        crate::storage::write_json_secret(&path()?, stored)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "claude_grant_store_tests.rs"]
mod grant_store_tests;

#[cfg(test)]
#[path = "claude_publication_tests.rs"]
mod publication_tests;

fn source_key(source: Source, credentials: &ClaudeCredentials) -> Result<String> {
    Ok(fingerprint(&[
        path()?.as_os_str().as_encoded_bytes(),
        source.id().as_bytes(),
        source.path()?.as_os_str().as_encoded_bytes(),
        credentials.access_token.as_bytes(),
        credentials.refresh_token.as_bytes(),
    ]))
}

fn token_matches(credentials: &ClaudeCredentials, access: &str, refresh: &str) -> bool {
    if credentials.refresh_token.is_empty() {
        !access.is_empty() && access == credentials.access_token
    } else {
        refresh == credentials.refresh_token
    }
}

fn sources() -> impl Iterator<Item = Source> {
    [
        Source::Claude(ExternalClaudeAuthSource::ClaudeCode),
        Source::Native,
        Source::Claude(ExternalClaudeAuthSource::OpenCode),
    ]
    .into_iter()
    .chain(
        crate::auth::external::detected_sources()
            .into_iter()
            .filter(|source| *source != ExternalAuthSource::OpenCode)
            .map(Source::Other),
    )
}

#[path = "claude_external_binding.rs"]
mod binding;

pub(in crate::auth) use binding::prepare_saved_refresh;
