// Purpose: Capture approved external logins, bind matching saved records and commit verified successors.
// Invariants: Recheck consent and grant identity before publishing, then carry usage only after the write succeeds.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// └── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
use super::*;

impl ExternalClaudeRefreshSource {
    pub(in crate::auth) fn capture_login(
        credentials: &ClaudeCredentials,
        login: &LoginSource,
    ) -> Result<Option<Self>> {
        let (source, original) = match login {
            LoginSource::File(path) => {
                let source = Source::Claude(ExternalClaudeAuthSource::ClaudeCode);
                anyhow::ensure!(source.path()? == *path, "Claude login source path changed");
                (source, load_claude_code_credentials()?)
            }
            LoginSource::Native => {
                let Some(original) = load_claude_code_env_credentials() else {
                    return Ok(None);
                };
                (Source::Native, original)
            }
        };
        let original_pair = credentials.access_token == original.access_token
            && credentials.refresh_token == original.refresh_token;
        let (current, ClaudeRefreshSource::External(proof)) = resolve(source, original)? else {
            anyhow::bail!("Claude login source changed")
        };
        anyhow::ensure!(
            original_pair
                || credentials.access_token == current.access_token
                    && credentials.refresh_token == current.refresh_token,
            "Claude login grant changed"
        );
        Ok(Some(proof))
    }

    pub(crate) fn capture_tokens(access: &str, refresh: &str) -> Result<Self> {
        Self::capture_optional(access, refresh)?
            .context("Claude external login or approval changed before refresh")
    }

    pub(in crate::auth) fn capture_optional(access: &str, refresh: &str) -> Result<Option<Self>> {
        let original = ClaudeCredentials {
            access_token: access.to_owned(),
            refresh_token: refresh.to_owned(),
            expires_at: 0,
            scopes: Vec::new(),
            subscription_type: None,
        };
        let mut captured = None;
        for source in sources() {
            if source.validate(&original).is_ok() {
                anyhow::ensure!(
                    captured.is_none(),
                    "Claude external refresh source is ambiguous; reload the selected login"
                );
                let (_, proof) = resolve(source, original.clone())?;
                if let ClaudeRefreshSource::External(proof) = proof {
                    captured = Some(proof);
                }
            }
        }
        Ok(captured)
    }

    pub(in crate::auth) fn saved_pin(&self) -> Option<&jcode_provider_core::AccountPin> {
        self.saved_pin.as_ref()
    }

    pub(in crate::auth) fn bind_saved(&self, pin: &jcode_provider_core::AccountPin) -> Result<()> {
        let (home, _home_pin) = crate::storage::pin_jcode_dir()?;
        let _account_lock = crate::auth::account_store::lock_store(&home, "auth.json")?;
        self.source.validate(&self.original)?;
        anyhow::ensure!(
            source_key(self.source, &self.original)? == self.key,
            "Claude source home changed"
        );
        anyhow::ensure!(
            self.saved_pin
                .as_ref()
                .is_some_and(|saved| saved.record_id == pin.record_id),
            "Claude external saved record changed"
        );
        let current = crate::auth::account_pins::load_claude(pin)?.0;
        anyhow::ensure!(
            list_accounts()?
                .iter()
                .filter(|account| account.refresh == current.refresh_token)
                .count()
                == 1,
            "Claude external saved grant is ambiguous"
        );
        let (_, expected) = capture_refresh_pin(pin, &current.refresh_token)?;
        let mut auth = load_auth_file()?;
        let known = primary_pin(&auth, &self.key, &self.original)?;
        let mut recovered = None;
        if let Some(saved) = &known {
            anyhow::ensure!(
                saved.record_id == pin.record_id,
                "Claude external saved record was replaced"
            );
        } else {
            let _overlay_lock = crate::auth::account_store::lock_store(&home, FILE)?;
            let stored = rotations()?;
            let mut successor = self.original.clone();
            if !successor.refresh_token.is_empty() {
                follow_grant(&mut successor, &stored)?;
            }
            if let Some(entry) = stored.get(&self.key) {
                if let Some(saved) = &entry.saved_pin {
                    anyhow::ensure!(
                        saved.record_id == pin.record_id,
                        "Claude external saved record was replaced"
                    );
                }
                successor.access_token = entry.tokens.access_token.clone();
                successor.refresh_token = entry.tokens.refresh_token.clone();
                successor.expires_at = entry.tokens.expires_at;
                successor.scopes = entry.tokens.scopes.clone();
                follow_grant(&mut successor, &stored)?;
            }
            if current.refresh_token == self.original.refresh_token
                && successor.refresh_token != current.refresh_token
            {
                let tokens = OAuthTokens {
                    access_token: successor.access_token,
                    refresh_token: successor.refresh_token,
                    expires_at: successor.expires_at,
                    id_token: None,
                    scopes: successor.scopes,
                };
                let updated = apply_refresh_account(&mut auth, &expected, &tokens)?;
                recovered = Some((updated, tokens.access_token));
            }
        }
        let bindings = admission_bindings(&self.key, &self.original, pin, &current.refresh_token)?;
        source_store::save(&auth, &bindings)?;
        if let Some((updated, access)) = recovered {
            for (label, previous_access) in updated {
                crate::usage::carry_anthropic_usage_across_token_refresh(
                    &label,
                    &previous_access,
                    &access,
                );
                crate::usage::invalidate_anthropic_usage_auth_failure(&label);
            }
        }
        Ok(())
    }

    pub(in crate::auth) fn is_original_generation(&self, current: &ClaudeCredentials) -> bool {
        current.access_token == self.original.access_token
            && current.refresh_token == self.original.refresh_token
    }

    pub(in crate::auth) fn flight_key(&self, refresh_token: &str) -> Result<String> {
        anyhow::ensure!(
            source_key(self.source, &self.original)? == self.key,
            "Claude source home changed"
        );
        grant_flight_key(refresh_token)
    }

    pub(in crate::auth) fn admit(&self) -> Result<(ClaudeCredentials, Self)> {
        self.reload()?;
        let (credentials, source) = if self.saved_pin.is_some() {
            (self.reload()?, self.clone())
        } else {
            let (credentials, ClaudeRefreshSource::External(source)) =
                resolve(self.source, self.original.clone())?
            else {
                anyhow::bail!("Claude external refresh source changed")
            };
            (credentials, source)
        };
        if let Some(pin) = source.saved_pin() {
            source.bind_saved(pin)?;
            return Ok((source.reload()?, source));
        }
        Ok((credentials, source))
    }

    pub(in crate::auth) fn preflight_binding(&self) -> Result<()> {
        self.reload()?;
        let _account = crate::auth::account_store::lock_home_store("auth.json")?;
        save_auth_file(&load_auth_file()?)
    }

    pub(in crate::auth) fn publish_account_admission(
        &self,
        account: &AnthropicAccount,
        auth: &JcodeAuthFile,
        admitted_refresh: &str,
    ) -> Result<()> {
        let (home, _home_pin) = crate::storage::pin_jcode_dir()?;
        let _account = crate::auth::account_store::lock_store(&home, "auth.json")?;
        let _overlay = crate::auth::account_store::lock_store(&home, FILE)?;
        self.source.validate(&self.original)?;
        anyhow::ensure!(
            source_key(self.source, &self.original)? == self.key,
            "Claude source home changed"
        );
        let pin = jcode_provider_core::AccountPin {
            label: account.label.clone(),
            identity: crate::auth::account_pins::claude_identity(account),
            record_id: account.record_id.clone(),
        };
        anyhow::ensure!(
            pin.record_id.is_some(),
            "Claude admission requires a record UUID"
        );
        if let Some(original) = &self.saved_pin {
            anyhow::ensure!(
                original.record_id == pin.record_id,
                "Claude admission record was replaced"
            );
        }
        let bindings = admission_bindings(&self.key, &self.original, &pin, admitted_refresh)?;
        // The source authority and its only token record share one atomic publication.
        source_store::save(auth, &bindings)?;
        #[cfg(test)]
        source_store::checkpoint(source_store::Phase::SourcePublished)?;
        Ok(())
    }

    pub(in crate::auth) fn reload(&self) -> Result<ClaudeCredentials> {
        self.source.validate(&self.original).map_err(|_| {
            anyhow::anyhow!("Claude external login or approval changed; refresh was not saved")
        })?;
        anyhow::ensure!(
            source_key(self.source, &self.original)? == self.key,
            "Claude source home changed"
        );
        if let Some(pin) = &self.saved_pin {
            source_store::check_source_binding(
                &load_auth_file()?,
                &self.key,
                &self.original.refresh_token,
            )?;
            return Ok(crate::auth::account_pins::load_claude(pin)?.0);
        }
        let (credentials, current) = resolve(self.source, self.original.clone())?;
        anyhow::ensure!(
            matches!(current, ClaudeRefreshSource::External(current) if current.key == self.key),
            "Claude external login changed; refresh was not saved"
        );
        Ok(credentials)
    }

    pub(in crate::auth) fn commit(
        &self,
        expected: &ClaudeCredentials,
        tokens: &OAuthTokens,
    ) -> Result<()> {
        let (home, _home_pin) = crate::storage::pin_jcode_dir()?;
        let _account_lock = crate::auth::account_store::lock_store(&home, "auth.json")?;
        let _lock = crate::auth::account_store::lock_store(&home, FILE)?;
        let current = self.reload()?;
        anyhow::ensure!(
            self.saved_pin.is_none(),
            "Saved Claude rotations must use their captured record"
        );
        anyhow::ensure!(
            !tokens.access_token.is_empty() && !tokens.refresh_token.is_empty(),
            "Claude external refresh returned empty credentials"
        );
        if let Some(pin) = primary_pin(&load_auth_file()?, &self.key, &self.original)? {
            anyhow::ensure!(
                current.refresh_token == expected.refresh_token,
                "Claude admission grant changed during refresh"
            );
            let (label, captured) = capture_refresh_pin(&pin, &expected.refresh_token)?;
            return commit_captured_refresh(
                &label,
                Some(&captured),
                &expected.refresh_token,
                tokens,
            );
        }
        let mut stored = rotations()?;
        if let Some(entry) = stored.get(&self.key)
            && let Some(pin) = &entry.saved_pin
        {
            let mut admitted = ClaudeCredentials {
                access_token: entry.tokens.access_token.clone(),
                refresh_token: entry.tokens.refresh_token.clone(),
                expires_at: entry.tokens.expires_at,
                scopes: entry.tokens.scopes.clone(),
                subscription_type: None,
            };
            follow_grant(&mut admitted, &stored)?;
            anyhow::ensure!(
                admitted.access_token == expected.access_token
                    && admitted.refresh_token == expected.refresh_token,
                "Claude admission grant changed during refresh"
            );
            let (label, captured) = capture_refresh_pin(pin, &expected.refresh_token)?;
            commit_captured_refresh(&label, Some(&captured), &expected.refresh_token, tokens)?;
            return Ok(());
        }
        anyhow::ensure!(
            current.access_token == expected.access_token
                && current.refresh_token == expected.refresh_token,
            "Claude external refresh was superseded; refreshed tokens were not saved"
        );
        stored.insert(
            grant_key(&expected.refresh_token)?,
            Rotation {
                tokens: tokens.clone(),
                saved_pin: None,
            },
        );
        crate::storage::write_json_secret(&path()?, &stored)?;
        crate::usage::carry_anthropic_usage_across_token_refresh(
            "",
            &expected.access_token,
            &tokens.access_token,
        );
        Ok(())
    }

    pub(in crate::auth) fn commit_registered_admission(
        &self,
        label: &str,
        expected: &ClaudeCredentials,
        tokens: &OAuthTokens,
    ) -> Result<bool> {
        let (home, _home_pin) = crate::storage::pin_jcode_dir()?;
        let _account = crate::auth::account_store::lock_store(&home, "auth.json")?;
        let _overlay = crate::auth::account_store::lock_store(&home, FILE)?;
        let pin = primary_pin(&load_auth_file()?, &self.key, &self.original)?;
        let pin = match pin {
            Some(pin) => Some(pin),
            None => rotations()?
                .get(&self.key)
                .and_then(|entry| entry.saved_pin.clone()),
        };
        let Some(pin) = pin else {
            return Ok(false);
        };
        if let Some(claimed) = load_auth_file()?
            .anthropic_accounts
            .iter()
            .find(|account| account.label == label)
        {
            anyhow::ensure!(
                claimed.record_id == pin.record_id,
                "Claude validation destination was claimed by another login"
            );
        }
        self.commit(expected, tokens)?;
        Ok(true)
    }
}

pub(in crate::auth) fn prepare_saved_refresh(pin: &jcode_provider_core::AccountPin) -> Result<()> {
    let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let credentials = crate::auth::account_pins::load_claude(pin)?.0;
    let auth = load_auth_file()?;
    let stored = if auth
        .source_bindings
        .values()
        .any(|saved| saved.record_id == pin.record_id)
    {
        BTreeMap::new()
    } else {
        rotations()?
    };
    let mut proofs = Vec::new();
    for source in sources() {
        let mut bound = BTreeSet::new();
        while let Ok(original) = source.credentials_matching(|original| {
            source_key(source, original).is_ok_and(|key| {
                !bound.contains(&key)
                    && match primary_pin(&auth, &key, original) {
                        Err(_) => true,
                        Ok(Some(saved)) => saved.record_id == pin.record_id,
                        Ok(None) => {
                            match stored.get(&key).and_then(|entry| entry.saved_pin.as_ref()) {
                                Some(saved) => saved.record_id == pin.record_id,
                                None => token_matches(
                                    original,
                                    &credentials.access_token,
                                    &credentials.refresh_token,
                                ),
                            }
                        }
                    }
            })
        }) {
            bound.insert(source_key(source, &original)?);
            let (_, ClaudeRefreshSource::External(proof)) = resolve(source, original)? else {
                anyhow::bail!("Claude external refresh source changed")
            };
            proofs.push(proof);
        }
    }
    for proof in proofs {
        proof.bind_saved(pin)?;
    }
    Ok(())
}
