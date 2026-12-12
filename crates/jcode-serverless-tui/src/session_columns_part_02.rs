// Purpose: Preserve the session columns implementation in bounded source parts.

pub(super) fn render_session_rows(
    snap: &GatewayStatusSnapshot,
    width: usize,
    height: usize,
    cursor: usize,
    focused: bool,
    now: u64,
    page: SessionPage,
    host: Option<&AwsHostStatus>,
) -> Vec<Line<'static>> {
    let columns = match page {
        SessionPage::Activity => Columns::new(width),
        SessionPage::Accounts => Columns::accounts(width),
        SessionPage::Environments => Columns::environments(width),
    };
    let mut lines = vec![columns.row(
        "AGE",
        [
            "SESSION STATUS",
            "TENANT EMAIL",
            "RUNTIME/CLIENT",
            "TOKENS",
            "API EST $",
            "MODEL\u{1f}PROVIDER",
            "LAST PROMPT",
            "PLAN TITLE",
            if columns.0[8] < 7 { "OS" } else { "LOCAL OS" },
            "DIR / REPO",
            "HOURS LEFT/TOTAL",
            "SUBSCRIPTION",
            "EXEC ENV",
            "EC2 EST $/H",
            "LAST ERROR",
            "RUNTIME",
            "BUILD",
            "MAIN",
            "AUTO",
            "CPU% RAM DISK",
        ],
        width,
        true,
        HEADER,
        MUTED,
        MUTED,
        None,
        [MUTED; 2],
    )];
    let (live, offline) = session_order(snap);
    let count = live.len() + offline.len();
    if count == 0 {
        lines.push(fit_line(vec![s("No sessions recorded.", MUTED)], width));
        return lines;
    }
    let selected = cursor.min(count - 1);
    let last_error = |tenant: &str, session: &str| {
        snap.session_usage
            .iter()
            .find(|u| u.tenant_id == tenant && u.session_id == session)
            .and_then(|u| u.last_error.as_ref())
    };
    // Selecting a row reveals a full-width preview, also available on narrow screens.
    let detail = (focused && matches!(page, SessionPage::Activity) && height >= 2)
        .then(|| {
            live.iter()
                .chain(offline.iter().map(|(key, _)| key))
                .nth(selected)
        })
        .flatten()
        .and_then(|(t, s)| last_error(t, s));
    let height = height.saturating_sub(usize::from(detail.is_some()));
    let first = (selected + 1).saturating_sub(height);
    for (idx, ((tenant, session), status, age)) in live
        .into_iter()
        .map(|key| (key, "live", "-".into()))
        .chain(offline.into_iter().map(|(key, ended)| match ended {
            Some(ts) => (key, "closed", fmt_uptime(now.saturating_sub(ts))),
            None => (key, "offline", "unknown".into()),
        }))
        .enumerate()
        .skip(first)
        .take(height)
    {
        let (label, color) = match status {
            "live"
                if snap
                    .working_sessions
                    .iter()
                    .flatten()
                    .any(|(t, s)| t == tenant && s == session) =>
            {
                static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
                let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
                let frame = (START.get_or_init(Instant::now).elapsed().as_millis() / 150)
                    % frames.len() as u128;
                (format!("{} Working", frames[frame as usize]), GOOD)
            }
            "live" if snap.working_sessions.is_some() || snap.active_turns == 0 => {
                (idle::label(snap, tenant, session, now), WARN)
            }
            "live" => ("● Connected".into(), INPUT_TINT),
            "closed" => (
                format!("Closed {age} ago"),
                closed_status_color(
                    snap.session_usage
                        .iter()
                        .find(|u| u.tenant_id == tenant && u.session_id == session),
                ),
            ),
            _ if width < 72 => ("Offline (?)".into(), BAD),
            _ => ("Offline · unknown".into(), BAD),
        };
        // Gateway-proven onboarding session (tenant had never completed a turn).
        // Marked on the email so the status column keeps its full width.
        let email = if is_onboarding_session(snap, tenant, session) {
            format!("◆ {}", tenant_email(snap, tenant))
        } else {
            tenant_email(snap, tenant).to_owned()
        };
        let usage = snap
            .session_usage
            .iter()
            .find(|u| u.tenant_id == tenant && u.session_id == session);
        let provider = if let Some(usage) = usage {
            usage.provider.as_deref()
        } else {
            snap.recent_turns
                .iter()
                .filter(|t| t.tenant_id == tenant && t.session_id == session)
                .max_by_key(|t| t.at_unix_s)
                .map(|t| t.provider.as_str())
        };
        let route = match (provider, usage.and_then(|u| u.model.as_deref())) {
            (Some(p), Some(m)) => format!("{m}{ROUTE_SEP}{p}"),
            (Some(p), None) => format!("-{ROUTE_SEP}{p}"),
            (None, Some(m)) => format!("{m}{ROUTE_SEP}-"),
            _ => format!("-{ROUTE_SEP}-"),
        };
        let tokens = token_pair(
            usage.and_then(|u| u.input_tokens),
            usage.and_then(|u| u.output_tokens),
            usage.and_then(|u| u.tokens),
        );
        let cost = usage.and_then(|u| u.api_cost_usd).map(cost);
        let dir = snap
            .active_workers
            .iter()
            .filter(|w| w.tenant_id == tenant && w.session_id == session)
            .max_by_key(|w| w.connected_at_unix_s)
            .and_then(|w| w.workdir.as_deref())
            .unwrap_or("-");
        let baseline = usage
            .and_then(|u| u.stable_version_at_use.as_deref())
            .or_else(|| newest_baseline(snap));
        let versions = version_pair(
            usage.and_then(|u| u.runtime_version.as_deref()),
            usage.and_then(|u| u.client_version.as_deref()),
            columns.0[2],
        );
        let entitlement = snap
            .tenant_entitlements
            .iter()
            .find(|e| e.tenant_id == tenant);
        let quota = match entitlement.map(|e| (e.remaining_seconds, e.limit_seconds)) {
            Some((Some(left), Some(total))) => {
                format!("{}/{}", quota_hours(left), quota_hours(total))
            }
            Some((None, Some(total))) => format!("-/{}", quota_hours(total)),
            _ => "-".into(),
        };
        let hardware = if columns.0[13] > 0 {
            cost::tenant_compute_usd_per_hour(snap, host, tenant)
                .map(|v| format!("${v:.5}"))
                .unwrap_or_else(|| "-".into())
        } else {
            String::new()
        };
        let resources = session_resources(snap, tenant, session);
        let env_name = usage.and_then(|u| u.execution_env.as_deref());
        let env_label = match (env_name, usage.and_then(|u| u.execution_env_local)) {
            (Some(name), Some(local)) => {
                format!("[{}] {name}", if local { "local" } else { "remote" })
            }
            (name, None) => name.unwrap_or("-").to_owned(),
            (None, Some(_)) => "-".to_owned(),
        };
        let error_cell = usage
            .and_then(|u| u.last_error.as_ref())
            .map(|e| format!("{} ago {}", error_age(now, e.at_unix_s), e.message));
        let mut line = columns.row(
            &account_age(now, entitlement.and_then(|e| e.account_created_at_unix_s)),
            [
                &label,
                &email,
                &versions,
                &tokens,
                cost.as_deref().unwrap_or("-"),
                &route,
                usage.and_then(|u| u.last_prompt.as_deref()).unwrap_or("-"),
                usage.and_then(|u| u.plan_title.as_deref()).unwrap_or("-"),
                usage
                    .and_then(|u| u.client_os.as_deref())
                    .map(os_label)
                    .unwrap_or("-"),
                dir,
                &quota,
                entitlement.and_then(|e| e.plan.as_deref()).unwrap_or("-"),
                &env_label,
                &hardware,
                error_cell.as_deref().unwrap_or("-"),
                // Gateway sessions run here even when EXEC ENV points to a local worker.
                "serverless",
                &build_label(usage.and_then(|u| u.client_version.as_deref())),
                client_flag(usage.and_then(|u| u.client_version.as_deref()), "main"),
                client_flag(usage.and_then(|u| u.client_version.as_deref()), "au"),
                &resources,
            ],
            width,
            false,
            color,
            provider.map_or(MUTED, provider_color),
            entitlement
                .and_then(|e| {
                    let (left, total) = (e.remaining_seconds?, e.limit_seconds?);
                    if total == 0 {
                        return Some(if left == 0 { BAD } else { MUTED });
                    }
                    Some(health_color(
                        (100 * u128::from(left.min(total))).div_ceil(u128::from(total)) as u8,
                    ))
                })
                .unwrap_or(MUTED),
            usage.and_then(|u| u.prompt_count),
            [
                freshness(usage.and_then(|u| u.runtime_version.as_deref()), baseline),
                freshness(usage.and_then(|u| u.client_version.as_deref()), baseline),
            ],
        );
        if focused && idx == selected {
            line = line.style(Style::default().bg(SELECTION));
        }
        lines.push(line);
    }
    if let Some(e) = detail {
        lines.push(Line::from(s(
            clip_str(
                &format!(
                    "Last error ({} ago): {}",
                    error_age(now, e.at_unix_s),
                    e.message
                ),
                width,
            ),
            BAD,
        )));
    }
    lines
}

/// Executor CPU share of the host over the last window, peak heap of the
/// current/last turn, and the session file size.
/// Partial attribution: shared RSS and I/O waits are not assignable to a session.
fn session_resources(snap: &GatewayStatusSnapshot, tenant: &str, session: &str) -> String {
    let Some(hw) = snap.tenant_hardware.as_ref() else {
        return "-".into();
    };
    let cpu = hw.turn_cpu_window_secs.map(|_| {
        hw.session_cpu_host_shares
            .get(tenant)
            .and_then(|m| m.get(session))
            .copied()
            .unwrap_or(0.0)
    });
    let disk = hw
        .session_disk_bytes
        .get(tenant)
        .and_then(|m| m.get(session))
        .copied();
    let ram = hw
        .session_ram_bytes
        .get(tenant)
        .and_then(|m| m.get(session))
        .copied();
    if cpu.is_none() && ram.is_none() && disk.is_none() {
        return "-".into();
    }
    format!(
        "{} {} {}",
        cpu.map_or("-".into(), |c| format!("{:.1}%", c * 100.0)),
        ram.map_or("-".into(), short_bytes),
        disk.map_or("-".into(), short_bytes)
    )
}

fn short_bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n}B"),
        1024..1_048_576 => format!("{}K", n / 1024),
        1_048_576..1_073_741_824 => format!("{:.1}M", n as f64 / 1_048_576.0),
        _ => format!("{:.1}G", n as f64 / 1_073_741_824.0),
    }
}

fn resource_color(value: &str) -> ratatui::style::Color {
    match value
        .split_once('%')
        .and_then(|(c, _)| { let Ok(cost) = c.parse::<f64>() else { return None }; (cost >= 0.0 && cost.is_finite()).then_some(cost) })
    {
        Some(c) if c >= 25.0 => BAD,
        Some(c) if c >= 5.0 => WARN,
        Some(c) if c > 0.0 => GOOD,
        _ => MUTED,
    }
}

fn error_age(now: u64, at: u64) -> String {
    let seconds = now.saturating_sub(at);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

#[cfg(test)]
mod model_color_tests {
    use super::*;

    #[test]
    fn latest_big_three_models_are_green() {
        for m in [
            "claude-opus-5-5",
            "gpt-6.1-sol",
            "gemini-4-neon-low",
            "openai/gpt-6.1-sol",
        ] {
            assert_eq!(model_color(m), GOOD, "{m}");
        }
        for m in [
            "claude-opus-4-8",
            "claude-sonnet-4-20250514",
            "gpt-5.6-luna",
            "gemini-3.1-pro",
        ] {
            assert_eq!(model_color(m), WARN, "{m}");
        }
        for m in ["llama3.2", "-", "sonnet"] {
            assert_eq!(model_color(m), INK, "{m}");
        }
    }
}

#[cfg(test)]
mod token_counter_bounds_tests {
    use super::*;
    #[test]
    fn invalid_counters_do_not_become_zero_or_saturated_volume() {
        for value in ["NaN", "inf", "-1", "1e300E", "garbage", ""] {
            assert_eq!(parse_compact_tokens(value), None, "{value}");
        }
        assert_eq!(parse_compact_tokens("1.5K"), Some(1500));
        assert_eq!(parse_compact_tokens("0"), Some(0));
    }
}
