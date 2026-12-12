// Purpose: Keep app helpers in bounded source units.
impl App {

    /// Human-facing profile label for KV-cache diagnostics (#1286).
    ///
    /// Kept separate from [`Self::kv_cache_provider_name`] on purpose: the
    /// baseline stores the machine id, while people reading `KV_CACHE_USAGE`
    /// want the profile the session actually talks to.
    fn kv_cache_provider_label(&self) -> String {
        if self.uses_server_or_replay_metadata() {
            self.remote_provider_name
                .clone()
                .unwrap_or_else(|| self.provider.display_name())
        } else {
            self.provider.display_name()
        }
    }
}
impl App {

    /// OAuth account serving requests, so an account failover (e.g. after a
    /// 429) is attributed instead of looking like an unexplained eviction.
    fn kv_cache_account(&self) -> Option<String> {
        if self.is_remote
            && let Some(label) = self.remote_provider_oauth_account_label.as_deref()
            && !label.is_empty()
        {
            return Some(label.to_string());
        }
        let method = self.current_route_api_method()?;
        jcode_provider_core::oauth_account_label(&method).map(str::to_string)
    }
}
impl App {

    fn kv_cache_provider_model(&self) -> String {
        if self.uses_server_or_replay_metadata() {
            self.remote_provider_model
                .clone()
                .unwrap_or_else(|| self.provider.model())
        } else {
            self.provider.model()
        }
    }
}
