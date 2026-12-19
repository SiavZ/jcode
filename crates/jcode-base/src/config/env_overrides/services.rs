// Purpose: Apply search, source trust, review, ambient, relay, gateway, power and provider choices.
// Invariants: Separate path grants from source IDs and preserve Copilot propagation without exporting Gemini configuration.
// Outbound module/file tree:
// crates/jcode-base/src/config/env_overrides/services.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-config-types/src/lib.rs
// └── crates/jcode-env/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/config/env_overrides/services.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// └── crates/jcode-base/src/config_tests/reload.rs
use super::*;

impl Config {
    #[expect(
        clippy::collapsible_if,
        reason = "Environment override parsing is intentionally explicit and grouped by config area"
    )]
    pub(super) fn apply_service_overrides(&mut self) {
        // Web search
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_ENGINE")
            && let Some(engine) = WebSearchEngine::parse(&v)
        {
            self.websearch.engine = engine;
        }
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_FALLBACK_ENGINES") {
            let engines = parse_env_list(&v)
                .into_iter()
                .filter_map(|item| WebSearchEngine::parse(&item))
                .collect::<Vec<_>>();
            if !engines.is_empty() {
                self.websearch.fallback_engines = engines;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_BING_API_KEY")
            && !v.trim().is_empty()
        {
            self.websearch.bing_api_key = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_BING_API_KEY_ENV")
            && !v.trim().is_empty()
        {
            self.websearch.bing_api_key_env = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_BING_MARKET")
            && !v.trim().is_empty()
        {
            self.websearch.bing_market = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SEARXNG_URL")
            && !v.trim().is_empty()
        {
            self.websearch.searxng_url = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_PREFER_NATIVE")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.websearch.prefer_native = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_NATIVE_MAX_USES")
            && let Ok(parsed) = v.trim().parse::<u32>()
        {
            self.websearch.native_max_uses = (parsed > 0).then_some(parsed);
        }
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_NATIVE_ALLOWED_DOMAINS") {
            self.websearch.native_allowed_domains = parse_env_list(&v);
        }
        if let Ok(v) = jcode_env::var("JCODE_WEBSEARCH_NATIVE_BLOCKED_DOMAINS") {
            self.websearch.native_blocked_domains = parse_env_list(&v);
        }

        if let Ok(v) = jcode_env::var("JCODE_TRUSTED_EXTERNAL_AUTH_SOURCES") {
            let mut source_ids = Vec::new();
            let mut source_paths = Vec::new();
            for value in parse_env_list(&v) {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.contains('|') {
                    source_paths.push(trimmed.to_ascii_lowercase());
                } else {
                    source_ids.push(trimmed.to_ascii_lowercase());
                }
            }
            self.auth.trusted_external_sources = source_ids;
            self.auth.trusted_external_source_paths = source_paths;
        }

        // Autoreview
        if let Ok(v) = jcode_env::var("JCODE_AUTOREVIEW_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.autoreview.enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AUTOREVIEW_MODEL") {
            let trimmed = v.trim();
            self.autoreview.model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }

        // Autojudge
        if let Ok(v) = jcode_env::var("JCODE_AUTOJUDGE_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.autojudge.enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AUTOJUDGE_MODEL") {
            let trimmed = v.trim();
            self.autojudge.model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }

        // Ambient
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.ambient.enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_PROVIDER") {
            self.ambient.provider = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_MODEL") {
            self.ambient.model = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_MIN_INTERVAL") {
            if let Ok(parsed) = v.trim().parse::<u32>() {
                self.ambient.min_interval_minutes = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_MAX_INTERVAL") {
            if let Ok(parsed) = v.trim().parse::<u32>() {
                self.ambient.max_interval_minutes = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_PROACTIVE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.ambient.proactive_work = parsed;
            }
        }

        // Safety / notifications
        if let Ok(v) = jcode_env::var("JCODE_NTFY_TOPIC") {
            self.safety.ntfy_topic = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_NTFY_SERVER") {
            self.safety.ntfy_server = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SMTP_PASSWORD") {
            self.safety.email_password = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_EMAIL_TO") {
            self.safety.email_to = Some(v);
            self.safety.email_enabled = true;
        }
        if let Ok(v) = jcode_env::var("JCODE_IMAP_HOST") {
            self.safety.email_imap_host = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_EMAIL_REPLY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.email_reply_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_TELEGRAM_BOT_TOKEN") {
            self.safety.telegram_bot_token = Some(v);
            self.safety.telegram_enabled = true;
        }
        if let Ok(v) = jcode_env::var("JCODE_TELEGRAM_CHAT_ID") {
            self.safety.telegram_chat_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_TELEGRAM_REPLY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.telegram_reply_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_DISCORD_BOT_TOKEN") {
            self.safety.discord_bot_token = Some(v);
            self.safety.discord_enabled = true;
        }
        if let Ok(v) = jcode_env::var("JCODE_DISCORD_CHANNEL_ID") {
            self.safety.discord_channel_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_DISCORD_BOT_USER_ID") {
            self.safety.discord_bot_user_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_DISCORD_REPLY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.discord_reply_enabled = parsed;
            }
        }
        // Jade cloud relay channel
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_API_BASE") {
            self.safety.jade_relay_api_base = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_TOKEN") {
            self.safety.jade_relay_token = Some(v);
            self.safety.jade_relay_enabled = true;
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_TOKEN_ID") {
            self.safety.jade_relay_token_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_USER_ID") {
            self.safety.jade_relay_user_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_SESSION_ID") {
            self.safety.jade_relay_session_id = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.jade_relay_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_REPLY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.jade_relay_reply_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_LAUNCH_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.safety.jade_relay_launch_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_JADE_RELAY_LAUNCH_WORKING_DIR") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.safety.jade_relay_launch_working_dir = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AMBIENT_VISIBLE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.ambient.visible = parsed;
            }
        }

        // Gateway (iOS/web)
        if let Ok(v) = jcode_env::var("JCODE_GATEWAY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.gateway.enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_GATEWAY_PORT") {
            if let Ok(parsed) = v.trim().parse::<u16>() {
                self.gateway.port = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_GATEWAY_BIND_ADDR") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.gateway.bind_addr = trimmed.to_string();
            }
        }

        if let Ok(v) = jcode_env::var("JCODE_HIBERNATION_IDLE_SECS") {
            if let Ok(seconds) = v.trim().parse::<u64>() {
                self.session.hibernation_idle_secs = seconds;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_HIBERNATION_MODE") {
            if let Some(mode) = jcode_config_types::HibernationMode::parse(&v) {
                self.session.hibernation_mode = mode;
            }
        }

        // Power management
        if let Ok(v) = jcode_env::var("JCODE_PREVENT_SLEEP_WHILE_STREAMING") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.power.prevent_sleep_while_streaming = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_BLOCK_LID_CLOSE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.power.block_lid_close = parsed;
            }
        }

        // Provider
        if let Ok(v) = jcode_env::var("JCODE_MODEL") {
            self.provider.default_model = Some(v);
        }
        if let Ok(v) = jcode_env::var("JCODE_PROVIDER") {
            let trimmed = v.trim().to_lowercase();
            if !trimmed.is_empty() {
                self.provider.default_provider = Some(trimmed);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_OPENAI_REASONING_EFFORT") {
            let trimmed = v.trim().to_string();
            if !trimmed.is_empty() {
                self.provider.openai_reasoning_effort = Some(trimmed);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_ANTHROPIC_REASONING_EFFORT") {
            let trimmed = v.trim().to_string();
            if !trimmed.is_empty() {
                self.provider.anthropic_reasoning_effort = Some(trimmed);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_OPENAI_TRANSPORT") {
            let trimmed = v.trim().to_string();
            if !trimmed.is_empty() {
                self.provider.openai_transport = Some(trimmed);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_OPENAI_SERVICE_TIER") {
            let trimmed = v.trim().to_string();
            if !trimmed.is_empty() {
                self.provider.openai_service_tier = Some(trimmed);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_OPENAI_NATIVE_COMPACTION_MODE") {
            let trimmed = v.trim().to_ascii_lowercase();
            if !trimmed.is_empty() {
                self.provider.openai_native_compaction_mode = trimmed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_OPENAI_NATIVE_COMPACTION_THRESHOLD_TOKENS") {
            if let Ok(parsed) = v.trim().parse::<usize>() {
                if parsed > 0 {
                    self.provider.openai_native_compaction_threshold_tokens = parsed;
                }
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_PRESERVE_REASONING_CONTEXT") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.provider.preserve_reasoning_context = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_CROSS_PROVIDER_FAILOVER") {
            if let Some(mode) = CrossProviderFailoverMode::parse(&v) {
                self.provider.cross_provider_failover = mode;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER") {
            if let Some(enabled) = parse_env_bool(&v) {
                self.provider.same_provider_account_failover = enabled;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_ACCOUNT_FAILOVER_RETURN_HOME") {
            if let Some(enabled) = parse_env_bool(&v) {
                self.provider.account_failover_return_home = enabled;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_STREAM_IDLE_TIMEOUT_SECS") {
            if let Ok(parsed) = v.trim().parse::<u64>() {
                if parsed > 0 {
                    self.provider.stream_idle_timeout_secs = parsed;
                }
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MAX_RETRIES")
            && let Ok(parsed) = v.trim().parse::<u32>()
            && parsed > 0
        {
            self.provider.max_retries = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_RETRY_BACKOFF_CAP_SECS")
            && let Ok(parsed) = v.trim().parse::<u64>()
            && parsed > 0
        {
            self.provider.retry_backoff_cap_secs = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_REQUEST_COMPRESSION")
            && !v.trim().is_empty()
        {
            self.provider.request_compression = v.trim().to_ascii_lowercase();
        }

        // Copilot premium mode: env var overrides config
        // If set in config but not in env, propagate config -> env
        if let Ok(v) = jcode_env::var("JCODE_COPILOT_PREMIUM") {
            self.provider.copilot_premium = Some(v);
        } else if let Some(ref mode) = self.provider.copilot_premium {
            let env_val = match mode.as_str() {
                "zero" | "0" => "0",
                "one" | "1" => "1",
                _ => "",
            };
            if !env_val.is_empty() {
                crate::env::set_var("JCODE_COPILOT_PREMIUM", env_val);
            }
        }

        // Explicit environment overrides win, but never export config values:
        // self-written env would mask subsequent config edits/removals.
        if let Ok(v) = jcode_env::var(jcode_config_types::CLAUDE_CODE_BIN_ENV) {
            let v = v.trim();
            if !v.is_empty() {
                self.provider.claude_code.binary = v.to_string();
            }
        }

        if let Ok(v) = jcode_env::var("JCODE_GEMINI_FORCE_OAUTH") {
            self.provider.gemini_force_oauth = parse_env_bool(&v).unwrap_or(false);
        }

        if let Ok(v) = jcode_env::var("GOOGLE_CLOUD_PROJECT")
            .or_else(|_| jcode_env::var("GOOGLE_CLOUD_PROJECT_ID"))
        {
            let v = v.trim();
            if !v.is_empty() {
                self.provider.gemini_project = Some(v.to_string());
            }
        }
    }
}
