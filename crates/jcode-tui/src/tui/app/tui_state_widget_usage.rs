// Purpose: Select provider-specific usage and validate CLI snapshots for the active account.
// Invariants: Reject stale or mismatched reports and retain route-specific quota rejection evidence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: chrono [runtime]
//! Widget usage snapshots.

use super::*;

impl App {
    pub(super) fn widget_usage_info_inner(
        &self,
        route: WidgetRouteInfo,
        auth_method: crate::tui::info_widget::AuthMethod,
    ) -> Option<crate::tui::info_widget::UsageInfo> {
        let output_tps = if matches!(self.status, ProcessingStatus::Streaming) {
            self.compute_streaming_tps()
        } else {
            None
        };

        // Upstream's checked totals keep the fork's history+live sum and add cache-inclusive prompts.
        let (display_input_tokens, display_output_tokens) = self.observed_session_tokens();
        let (cache_read_tokens, cache_write_tokens) =
            <Self as crate::tui::TuiState>::streaming_cache_tokens(self);
        let tokens_partial = self.session_tokens_partial();

        let cost_based_usage = || crate::tui::info_widget::UsageInfo {
            provider: crate::tui::info_widget::UsageProvider::CostBased,
            primary_limit_label: None,
            five_hour: 0.0,
            five_hour_resets_at: None,
            secondary_limit_label: None,
            seven_day: 0.0,
            seven_day_resets_at: None,
            spark: None,
            spark_resets_at: None,
            total_cost: self.cost.total_cost as f32 + self.streaming.response_output.pending_cost,
            estimated_output_cost: if self.is_processing {
                self.streaming.response_output.estimated_output_cost()
            } else {
                0.0
            },
            tokens_partial,
            input_tokens: display_input_tokens,
            output_tokens: display_output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tps,
            limit_reached: false,
            available: self.cost.price_available()
                && (self.cost.priced
                    || self.cost.remote_call.receipt_usd().is_some()
                    || self.streaming.response_output.pending_cost > 0.0
                    || (self.is_processing
                        && self.streaming.response_output.estimated_output_cost() > 0.0)),
            stale: false,
            account_hint: None,
        };

        // A serverless wrapper can fail over without changing the local active
        // login. Resolve usage only for its served (or explicitly pinned) label.
        if !route.is_remote && self.provider.name() == "serverless" {
            use crate::tui::info_widget::{AuthMethod, UsageProvider};
            use crate::usage::MultiAccountProviderKind;
            let (provider, kind) = match auth_method {
                AuthMethod::AnthropicOAuth => (
                    UsageProvider::Anthropic,
                    MultiAccountProviderKind::Anthropic,
                ),
                AuthMethod::OpenAIOAuth => {
                    (UsageProvider::OpenAI, MultiAccountProviderKind::OpenAI)
                }
                AuthMethod::AnthropicApiKey | AuthMethod::OpenAIApiKey => {
                    return Some(cost_based_usage());
                }
                _ => return None,
            };
            return Some(remote_oauth_widget_usage_for_route(
                provider,
                None,
                self.provider.serving_oauth_account_label().as_deref(),
                provider == UsageProvider::OpenAI && self.usage_reset.openai_quota_rejected,
                output_tps,
                |label| crate::usage::cached_account_usage_status_snapshot(kind, label),
            ));
        }

        match route.provider {
            WidgetProviderKind::ClaudeCode => {
                let label = if route.is_remote {
                    self.window_accounts
                        .iter()
                        .find(|account| account.provider == "claude-code")
                        .and_then(|account| account.label.clone())
                } else {
                    self.provider.resolved_account_label(
                        jcode_provider_core::AccountProviderKind::ClaudeCode,
                    )
                };
                let local;
                let reports = if route.is_remote {
                    &self.usage_reset.remote_cli_accounts
                } else {
                    local = jcode_provider_core::cli_usage::cli_account_usage();
                    &local
                };
                let usage =
                    cli_widget_usage(label.as_deref(), reports, chrono::Utc::now(), output_tps);
                if usage.available || usage.limit_reached {
                    return Some(usage);
                }
                let linked_account = if route.is_remote {
                    self.remote_provider_oauth_account_label.clone()
                } else {
                    self.provider.serving_oauth_account_label()
                };
                if let Some(label) = linked_account {
                    let snapshot = if route.is_remote {
                        crate::usage::cached_account_usage_status_snapshot(
                            crate::usage::MultiAccountProviderKind::Anthropic,
                            &label,
                        )
                    } else {
                        crate::usage::get_anthropic_usage_for_label_sync(&label)
                    };
                    return Some(remote_oauth_widget_usage(
                        crate::tui::info_widget::UsageProvider::Anthropic,
                        snapshot.as_ref(),
                        false,
                        output_tps,
                    ));
                }
                Some(usage)
            }
            WidgetProviderKind::Copilot => Some(crate::tui::info_widget::UsageInfo {
                provider: crate::tui::info_widget::UsageProvider::Copilot,
                primary_limit_label: None,
                five_hour: 0.0,
                five_hour_resets_at: None,
                secondary_limit_label: None,
                seven_day: 0.0,
                seven_day_resets_at: None,
                spark: None,
                spark_resets_at: None,
                total_cost: 0.0,
                estimated_output_cost: 0.0,
                tokens_partial,
                input_tokens: display_input_tokens,
                output_tokens: display_output_tokens,
                cache_read_tokens: None,
                cache_write_tokens: None,
                output_tps,
                limit_reached: false,
                available: display_input_tokens > 0 || display_output_tokens > 0,
                stale: false,
                account_hint: None,
            }),
            WidgetProviderKind::Anthropic => {
                match auth_method {
                    crate::tui::info_widget::AuthMethod::AnthropicApiKey => {
                        return Some(cost_based_usage());
                    }
                    crate::tui::info_widget::AuthMethod::AnthropicOAuth => {}
                    _ => return None,
                }

                if route.is_remote {
                    // Daemon snapshots are authoritative for the bound account.
                    // Never call get_sync here: even a cache miss can start a
                    // local HTTP refresh with this machine's credentials.
                    return Some(remote_oauth_widget_usage_for_route(
                        crate::tui::info_widget::UsageProvider::Anthropic,
                        self.remote_credential_route_hint(),
                        self.remote_provider_oauth_account_label.as_deref(),
                        false,
                        output_tps,
                        |label| {
                            crate::usage::cached_account_usage_status_snapshot(
                                crate::usage::MultiAccountProviderKind::Anthropic,
                                label,
                            )
                        },
                    ));
                }

                if let Some(label) = self
                    .provider
                    .resolved_account_label(jcode_provider_core::AccountProviderKind::Claude)
                {
                    return Some(remote_oauth_widget_usage_for_route(
                        crate::tui::info_widget::UsageProvider::Anthropic,
                        None,
                        Some(&label),
                        false,
                        output_tps,
                        crate::usage::get_anthropic_usage_for_label_sync,
                    ));
                }
                let usage = crate::usage::get_sync();
                Some(crate::tui::info_widget::UsageInfo {
                    provider: crate::tui::info_widget::UsageProvider::Anthropic,
                    primary_limit_label: Some("5-hour".to_string()),
                    five_hour: usage.five_hour,
                    five_hour_resets_at: usage.five_hour_resets_at.clone(),
                    secondary_limit_label: Some("Weekly".to_string()),
                    seven_day: usage.seven_day,
                    seven_day_resets_at: usage.seven_day_resets_at.clone(),
                    spark: None,
                    spark_resets_at: None,
                    total_cost: 0.0,
                    estimated_output_cost: 0.0,
                    tokens_partial: false,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    output_tps,
                    limit_reached: false,
                    available: usage.last_error.is_none() && usage.fetched_at.is_some(),
                    stale: false,
                    account_hint: None,
                })
            }
            WidgetProviderKind::OpenAI => {
                match auth_method {
                    crate::tui::info_widget::AuthMethod::OpenAIApiKey => {
                        return Some(cost_based_usage());
                    }
                    crate::tui::info_widget::AuthMethod::OpenAIOAuth => {}
                    _ => return None,
                }

                if route.is_remote {
                    // The header reads the daemon's account cache by route label.
                    // An email lookup here would instead probe this machine's
                    // credentials and can show a different account's windows.
                    return Some(remote_oauth_widget_usage_for_route(
                        crate::tui::info_widget::UsageProvider::OpenAI,
                        self.remote_credential_route_hint(),
                        self.remote_provider_oauth_account_label.as_deref(),
                        self.usage_reset.openai_quota_rejected,
                        output_tps,
                        |label| {
                            crate::usage::cached_account_usage_status_snapshot(
                                crate::usage::MultiAccountProviderKind::OpenAI,
                                label,
                            )
                        },
                    ));
                }

                // The selected route is session-bound, unlike the global
                // active account. Never borrow another login's quota headroom.
                let openai_usage = self
                    .openai_widget_account_email()
                    .map(|email| crate::usage::get_openai_usage_for_email_sync(&email))
                    .unwrap_or_default();
                Some(crate::tui::info_widget::UsageInfo {
                    provider: crate::tui::info_widget::UsageProvider::OpenAI,
                    primary_limit_label: openai_usage
                        .five_hour
                        .as_ref()
                        .map(|window| window.name.trim_end_matches(" window").to_string()),
                    five_hour: openai_usage
                        .five_hour
                        .as_ref()
                        .map(|w| w.usage_ratio)
                        .unwrap_or(0.0),
                    five_hour_resets_at: openai_usage
                        .five_hour
                        .as_ref()
                        .and_then(|w| w.resets_at.clone()),
                    secondary_limit_label: openai_usage
                        .seven_day
                        .as_ref()
                        .map(|window| window.name.trim_end_matches(" window").to_string()),
                    seven_day: openai_usage
                        .seven_day
                        .as_ref()
                        .map(|w| w.usage_ratio)
                        .unwrap_or(0.0),
                    seven_day_resets_at: openai_usage
                        .seven_day
                        .as_ref()
                        .and_then(|w| w.resets_at.clone()),
                    spark: openai_usage.spark.as_ref().map(|w| w.usage_ratio),
                    spark_resets_at: openai_usage
                        .spark
                        .as_ref()
                        .and_then(|w| w.resets_at.clone()),
                    total_cost: 0.0,
                    estimated_output_cost: 0.0,
                    tokens_partial: false,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    output_tps,
                    limit_reached: openai_usage.hard_limit_reached
                        || self.usage_reset.openai_quota_rejected,
                    available: openai_usage.has_limits() && openai_usage.last_error.is_none(),
                    stale: false,
                    account_hint: None,
                })
            }
            WidgetProviderKind::Gemini
                if self.cost.priced || self.cost.remote_call.pricing.is_some() =>
            {
                Some(cost_based_usage())
            }
            WidgetProviderKind::Gemini => None,
            WidgetProviderKind::OpenRouter => {
                if route.is_remote {
                    return Some(cost_based_usage());
                }

                let runtime_provider = active_runtime_provider_key();
                let transport_state =
                    crate::provider::openrouter::OpenRouterTransportState::from_current_env(
                        runtime_provider.as_deref(),
                    );
                if transport_state.accrues_user_api_key_cost() {
                    Some(cost_based_usage())
                } else {
                    None
                }
            }
            WidgetProviderKind::OpenCode | WidgetProviderKind::CostBasedApiKey => {
                Some(cost_based_usage())
            }
            WidgetProviderKind::Unknown => None,
        }
    }
}

fn cli_widget_usage(
    instance: Option<&str>,
    reports: &[jcode_provider_core::cli_usage::CliAccountUsage],
    now: chrono::DateTime<chrono::Utc>,
    output_tps: Option<f32>,
) -> crate::tui::info_widget::UsageInfo {
    use crate::tui::info_widget::{UsageInfo, UsageProvider};
    let mut info = UsageInfo {
        provider: UsageProvider::Anthropic,
        output_tps,
        ..Default::default()
    };
    let Some(report) = instance.and_then(|instance| {
        reports.iter().find(|report| {
            !instance.is_empty() && report.instance_id == instance && report.provider == "anthropic"
        })
    }) else {
        return info;
    };
    let fresh = chrono::DateTime::parse_from_rfc3339(&report.checked_at)
        .is_ok_and(|at| (0..=300).contains(&(now - at.with_timezone(&chrono::Utc)).num_seconds()));
    if !fresh {
        return info;
    }
    let window = |kind: &str| {
        report.windows.iter().find(|window| {
            window.kind == kind
                && window.used_percent.is_finite()
                && (0.0..=100.0).contains(&window.used_percent)
                && window.resets_at.as_deref().is_none_or(|reset| {
                    chrono::DateTime::parse_from_rfc3339(reset).is_ok_and(|reset| reset > now)
                })
        })
    };
    if let Some(window) = window("session").or_else(|| window("other")) {
        info.primary_limit_label = Some(window.label.clone());
        info.five_hour = (window.used_percent / 100.0) as f32;
        info.five_hour_resets_at = window.resets_at.clone();
    }
    if let Some(window) = window("weekly") {
        info.secondary_limit_label = Some(window.label.clone());
        info.seven_day = (window.used_percent / 100.0) as f32;
        info.seven_day_resets_at = window.resets_at.clone();
    }
    info.available = info.primary_limit_label.is_some() || info.secondary_limit_label.is_some();
    info.limit_reached = report.exhausted && (info.available || report.windows.is_empty());
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use jcode_provider_core::cli_usage::{CliAccountUsage, CliUsageWindow};

    fn report(instance: &str, percent: f64, now: chrono::DateTime<chrono::Utc>) -> CliAccountUsage {
        CliAccountUsage {
            instance_id: instance.into(),
            provider: "anthropic".into(),
            label: "Same display name".into(),
            checked_at: now.to_rfc3339(),
            exhausted: false,
            windows: vec![CliUsageWindow {
                id: "five_hour".into(),
                kind: "session".into(),
                label: "5h".into(),
                used_percent: percent,
                resets_at: Some((now + chrono::Duration::hours(1)).to_rfc3339()),
                window_duration_mins: Some(300),
            }],
        }
    }

    #[test]
    fn cli_usage_tracks_selected_instance_and_rejects_stale_invalid_or_legacy_reports() {
        let now = chrono::Utc::now();
        let mut reports = vec![report("personal", 10.0, now), report("work", 85.0, now)];
        let personal = cli_widget_usage(Some("personal"), &reports, now, None);
        let work = cli_widget_usage(Some("work"), &reports, now, None);
        assert_eq!(personal.five_hour, 0.1);
        assert_eq!(work.five_hour, 0.85);
        assert!(work.available);
        for instance in [None, Some("missing"), Some("")] {
            assert!(!cli_widget_usage(instance, &reports, now, None).available);
        }
        assert!(
            !cli_widget_usage(
                Some("work"),
                &reports,
                now + chrono::Duration::minutes(6),
                None
            )
            .available
        );
        reports[1].windows[0].used_percent = f64::NAN;
        assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
        reports[1].windows[0].used_percent = 85.0;
        reports[1].windows[0].resets_at = Some((now - chrono::Duration::seconds(1)).to_rfc3339());
        assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
        reports[1].instance_id.clear();
        assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
    }

    #[test]
    fn cli_model_specific_quota_rejection_retains_its_reported_limit() {
        let now = chrono::Utc::now();
        let mut usage = report("work", 100.0, now);
        usage.exhausted = true;
        usage.windows[0].kind = "other".into();
        usage.windows[0].label = "Opus 7d".into();
        let info = cli_widget_usage(Some("work"), &[usage], now, None);
        assert!(info.available);
        assert!(info.limit_reached);
        assert_eq!(info.primary_limit_label.as_deref(), Some("Opus 7d"));
        assert_eq!(info.five_hour, 1.0);
    }

    #[test]
    fn remote_cli_usage_payload_replaces_previous_accounts_and_drives_the_panel() {
        use crate::protocol::{ServerEvent, SessionAccountInfo};
        use crate::tui::TuiState;
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("Claude Code".into());
        app.remote_provider_model = Some("claude-sonnet-4-6".into());
        app.window_accounts = vec![SessionAccountInfo {
            provider: "claude-code".into(),
            label: Some("work".into()),
            pinned: true,
            is_default: false,
        }];
        let event = |reports| ServerEvent::AccountUsage {
            id: 1,
            anthropic: Vec::new(),
            openai: Vec::new(),
            recoveries: Vec::new(),
            cli_accounts: reports,
        };
        app.apply_remote_account_usage(event(vec![report("work", 85.0, chrono::Utc::now())]));
        let data = app.info_widget_data();
        assert_eq!(data.usage_info.as_ref().unwrap().five_hour, 0.85);
        let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
        assert!(text.contains("claude code"), "{text}");
        assert!(text.contains("Account work"), "{text}");
        assert!(text.contains("15% left"), "{text}");
        app.apply_remote_account_usage(event(Vec::new()));
        let data = app.info_widget_data();
        assert!(!data.usage_info.as_ref().unwrap().available);
        let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
        assert!(text.contains("Usage unavailable"), "{text}");
        assert!(!text.contains("15% left"), "{text}");
        app.usage_reset.remote_cli_accounts = vec![report("work", 85.0, chrono::Utc::now())];
        app.reset_account_requests_for_new_connection();
        assert!(app.usage_reset.remote_cli_accounts.is_empty());
    }
}
