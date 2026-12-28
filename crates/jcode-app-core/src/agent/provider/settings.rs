// Purpose: Set and read per-session model overrides, provider key and route, saved label, title, review toggles and working directory.
// Invariants: Setting changes persist through the session and report failures, and the active credential is resolved from the provider itself.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// └── crates/jcode-provider-core/src/lib.rs
use super::*;

impl Agent {
    pub fn set_agent_model_override(&mut self, target: &str, model: Option<String>) -> Result<()> {
        self.session.save_prepared()?;
        self.session.set_agent_model_override(target, model)
    }

    pub fn subagent_model(&self) -> Option<String> {
        self.session.subagent_model.clone()
    }

    pub fn set_subagent_model(&mut self, model: Option<String>) -> Result<()> {
        self.session.subagent_model = model;
        self.log_env_snapshot("set_subagent_model");
        self.session.save()?;
        Ok(())
    }

    pub fn session_provider_key(&self) -> Option<String> {
        self.session.provider_key.clone()
    }

    /// API method/runtime route used to select the active model (e.g.
    /// "openai-api", "claude-oauth", "openai-compatible:nvidia-nim"). Spawned
    /// swarm agents inherit this so they reconstruct the coordinator's exact
    /// auth route instead of falling back to the config default.
    pub fn session_route_api_method(&self) -> Option<String> {
        if let Some(method) = self.provider.active_route_api_method() {
            return Some(method);
        }
        if let Some((method, label)) = self.observed_oauth_account_route() {
            return Some(format!("{method}@{label}"));
        }
        self.session.route_api_method.clone()
    }

    /// The credential the active provider will use for the next request, when
    /// the provider distinguishes OAuth (subscription) from API key (cost).
    /// Resolved authoritatively here so remote clients can render billing/usage
    /// without re-deriving it from the provider name.
    pub fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        self.provider.active_resolved_credential()
    }

    /// The worker's provider has already been selected and checked before construction.
    pub(crate) fn record_worker_route(
        &mut self,
        key: Option<String>,
        method: Option<String>,
        automatic: bool,
    ) {
        self.session.provider_key = key;
        self.session.route_api_method = method;
        self.session.allow_account_failover = automatic;
    }

    pub fn set_session_provider_key(&mut self, provider_key: Option<String>) {
        self.session.provider_key = provider_key;
    }

    /// Persist the session immediately, including a fresh one with no
    /// messages, so other processes can load it by id.
    pub fn persist_session_now(&mut self) -> Result<()> {
        self.session.save_prepared()
    }

    /// Bookmark or unbookmark the session, returning the effective label.
    pub fn set_session_saved(
        &mut self,
        saved: bool,
        label: Option<String>,
    ) -> Result<Option<String>> {
        let (label, outcome) = self.set_session_saved_with_receipt(saved, label)?;
        if let Some(warning) = outcome.maintenance_warning() {
            crate::logging::warn(&format!(
                "Session bookmark applied, but checkpoint maintenance failed: {warning}"
            ));
        }
        Ok(label)
    }

    pub(crate) fn set_session_saved_with_receipt(
        &mut self,
        saved: bool,
        label: Option<String>,
    ) -> Result<(Option<String>, crate::session::MetadataCommitOutcome)> {
        let outcome = self.session.set_saved_persisted(saved, label)?;
        Ok((self.session.save_label.clone(), outcome))
    }

    pub fn rename_session_title(&mut self, title: Option<String>) -> Result<String> {
        let (title, outcome) = self.rename_session_title_with_receipt(title)?;
        if let Some(warning) = outcome.maintenance_warning() {
            crate::logging::warn(&format!(
                "Session rename applied, but checkpoint maintenance failed: {warning}"
            ));
        }
        Ok(title)
    }

    pub(crate) fn rename_session_title_with_receipt(
        &mut self,
        title: Option<String>,
    ) -> Result<(String, crate::session::MetadataCommitOutcome)> {
        let snapshot = self.build_env_snapshot("rename_session", self.env_snapshot_detail());
        let outcome = self.session.rename_title_persisted(title, Some(snapshot))?;
        Ok((self.session.display_title_or_name().to_string(), outcome))
    }

    pub fn session_display_title_or_name(&self) -> String {
        self.session.display_title_or_name().to_string()
    }

    pub fn autoreview_enabled(&self) -> Option<bool> {
        self.session.autoreview_enabled
    }

    pub fn set_autoreview_enabled(&mut self, enabled: bool) -> Result<()> {
        self.session.autoreview_enabled = Some(enabled);
        self.log_env_snapshot("set_autoreview_enabled");
        self.session.save()?;
        Ok(())
    }

    pub fn autojudge_enabled(&self) -> Option<bool> {
        self.session.autojudge_enabled
    }

    pub fn set_autojudge_enabled(&mut self, enabled: bool) -> Result<()> {
        self.session.autojudge_enabled = Some(enabled);
        self.log_env_snapshot("set_autojudge_enabled");
        self.session.save()?;
        Ok(())
    }

    /// Set the working directory for this session
    pub fn set_working_dir(&mut self, dir: &str) {
        if self.session.working_dir.as_deref() == Some(dir) {
            return;
        }
        if self.session.original_working_dir.is_none()
            && self
                .session
                .messages
                .iter()
                .any(|message| message.role == Role::User)
        {
            self.session.original_working_dir = self.session.working_dir.clone();
        }
        self.session.working_dir = Some(dir.to_string());
        self.refresh_agents_md_snapshot();
        self.session.refresh_initial_session_context_message();
        self.log_env_snapshot("working_dir");
    }

    /// Get the working directory for this session
    pub fn working_dir(&self) -> Option<&str> {
        self.session.working_dir.as_deref()
    }

    /// Get the stored messages (for transcript export)
    pub fn messages(&self) -> &[StoredMessage] {
        &self.session.messages
    }
}
