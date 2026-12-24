// Purpose: Order live and closed sessions and assemble visible rows with tenant usage and resource details.
// Invariants: Use the same order for rendering and Enter, keep usage scoped to the session and reserve space for selected errors.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/session_columns_part_02.rs
// ├── crates/jcode-serverless-tui/src/cost.rs
// ├── crates/jcode-serverless-tui/src/idle.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/session_columns.rs
// ├── crates/jcode-serverless-tui/src/session_columns_part_01.rs
// ├── crates/jcode-serverless-tui/src/sources.rs
// ├── crates/jcode-serverless-tui/src/widgets.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless-tui/src/session_columns_part_02.rs
// ├── crates/jcode-serverless-tui/src/dashboard_part_01_tests.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests/accounting.rs
// ├── crates/jcode-serverless-tui/src/runtime.rs
// └── crates/jcode-serverless-tui/src/session_columns.rs
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionPage {
    Activity,
    Accounts,
    Environments,
}

#[derive(Clone, Copy)]
pub(crate) struct TableView {
    pub(super) page: SessionPage,
    pub(super) cursor: usize,
    pub(super) focused: bool,
    pub(super) now: u64,
}

impl SessionPage {
    pub(crate) fn view(self, cursor: usize, focused: bool, now: u64) -> TableView {
        TableView {
            page: self,
            cursor,
            focused,
            now,
        }
    }
}

#[cfg(test)]
pub(crate) fn session_lines(
    snap: &GatewayStatusSnapshot,
    width: usize,
    height: usize,
    cursor: usize,
    focused: bool,
    now: u64,
) -> Vec<Line<'static>> {
    render_session_rows(
        &Snapshot::prepare(snap.clone()),
        width,
        height,
        SessionPage::Activity.view(cursor, focused, now),
        None,
    )
    .0
}

#[cfg(test)]
pub(crate) fn account_lines(
    snap: &GatewayStatusSnapshot,
    width: usize,
    height: usize,
    cursor: usize,
    focused: bool,
    now: u64,
) -> Vec<Line<'static>> {
    render_session_rows(
        &Snapshot::prepare(snap.clone()),
        width,
        height,
        SessionPage::Accounts.view(cursor, focused, now),
        None,
    )
    .0
}

/// `(tenant, session)` of the row under `cursor` on the session pages.
pub(crate) fn selected_session(snap: &Snapshot, cursor: usize) -> Option<(String, String)> {
    let rows = &snap.rows;
    let row = rows.get(cursor).or_else(|| rows.last())?;
    Some((row.tenant.to_owned(), row.session.to_owned()))
}

#[cfg(test)]
pub(crate) fn render_session_rows(
    snap: &Snapshot,
    width: usize,
    height: usize,
    view: TableView,
    host: Option<&AwsHostStatus>,
) -> (Vec<Line<'static>>, bool) {
    let table = Table::new(snap, width, height, view);
    let mut lines = vec![table.heading()];
    let mut animated = false;
    for key in table.rows(host) {
        animated |= key.animated;
        lines.push(table.row(key));
    }
    lines.extend(table.detail);
    (lines, animated)
}

/// Layout is cheap to recompute on each cursor move. Only format a row when
/// its painted cells aren't already available in the viewport.
pub(super) struct Table<'a> {
    snap: &'a Snapshot,
    columns: Columns,
    width: usize,
    page: SessionPage,
    now: u64,
    selected: Option<usize>,
    visible: std::ops::Range<usize>,
    pub(super) detail: Option<Line<'static>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RowKey {
    pub(super) index: usize,
    selected: bool,
    pub(super) animated: bool,
    hourly: Option<f64>,
}

impl<'a> Table<'a> {
    pub(super) fn new(snap: &'a Snapshot, width: usize, height: usize, view: TableView) -> Self {
        let TableView {
            page,
            cursor,
            focused,
            now,
        } = view;
        let columns = match page {
            SessionPage::Activity => Columns::new(width),
            SessionPage::Accounts => Columns::accounts(width),
            SessionPage::Environments => Columns::environments(width),
        };
        let rows = &snap.rows;
        let selected = cursor.min(rows.len().saturating_sub(1));
        // A selection preview takes one row away from the scrolling body.
        let detail = if rows.is_empty() {
            Some(fit_line(vec![s("No sessions recorded.", MUTED)], width))
        } else if focused && height >= 2 {
            let target = &rows[selected];
            match page {
                SessionPage::Activity => target
                    .usage
                    .and_then(|i| snap.session_usage[i].last_error.as_ref())
                    .map(|e| {
                        let age = error_age(now, e.at_unix_s);
                        Line::from(s(
                            clip_str(&format!("Last error ({age} ago): {}", e.message), width),
                            BAD,
                        ))
                    }),
                SessionPage::Accounts => accounts::feedback(snap, &target.tenant).map(|value| {
                    Line::from(s(clip_str(&format!("Feedback: {value}"), width), INK))
                }),
                SessionPage::Environments => None,
            }
        } else {
            None
        };
        let height = height.saturating_sub(usize::from(detail.is_some()));
        let first = (selected + 1).saturating_sub(height);
        Self {
            snap,
            columns,
            width,
            page,
            now,
            selected: focused.then_some(selected),
            visible: first..(first + height).min(rows.len()),
            detail,
        }
    }

    pub(super) fn heading(&self) -> Line<'static> {
        let (columns, width) = (&self.columns, self.width);
        columns.row(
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
                "FEEDBACK",
            ],
            width,
            true,
            RowColors::HEADER,
            None,
        )
    }

    pub(super) fn rows(&self, host: Option<&AwsHostStatus>) -> impl Iterator<Item = RowKey> {
        let allocation = if self.columns.0[13] > 0 {
            cost::allocation(self.snap, host)
        } else {
            None
        };
        self.visible.clone().map(move |index| {
            let row = &self.snap.rows[index];
            RowKey {
                index,
                selected: self.selected == Some(index),
                // At width one fit_line replaces the whole row with an ellipsis.
                animated: self.width > 1 && self.columns.0[0] != 0 && row.animated(),
                // Key the effective value, including host identity/state and rate overrides.
                hourly: allocation.as_ref().map(|rate| rate(&row.tenant)),
            }
        })
    }

    pub(super) fn row(&self, key: RowKey) -> Line<'static> {
        let (snap, columns, now, width) = (self.snap, &self.columns, self.now, self.width);
        let row = &snap.rows[key.index];
        let (tenant, session) = (row.tenant.as_str(), row.session.as_str());
        let (label, color) = row.status(snap, now, width);
        // Gateway-proven onboarding session (tenant had never completed a turn).
        // Marked on the email so the status column keeps its full width.
        let email = if row.background && columns.0[0] == 0 {
            format!("BG {}", snap.email(tenant))
        } else if row.onboarding {
            format!("◆ {}", snap.email(tenant))
        } else {
            snap.email(tenant).to_owned()
        };
        let usage = row.usage.map(|i| &snap.session_usage[i]);
        let provider = if columns.0[5] == 0 {
            None
        } else if let Some(usage) = usage {
            usage.provider.as_deref()
        } else {
            row.turn.map(|i| snap.recent_turns[i].provider.as_str())
        };
        let route = if columns.0[5] > 0 {
            let model = usage.and_then(|u| u.model.as_deref()).unwrap_or("-");
            format!("{model}{ROUTE_SEP}{}", provider.unwrap_or("-"))
        } else {
            String::new()
        };
        let tokens = if columns.0[3] > 0 {
            token_pair(
                usage.and_then(|u| u.input_tokens),
                usage.and_then(|u| u.output_tokens),
                usage.and_then(|u| u.tokens),
            )
        } else {
            String::new()
        };
        let cost = usage
            .filter(|_| columns.0[4] > 0)
            .and_then(|u| u.api_cost_usd)
            .map(cost);
        let dir = row
            .worker
            .and_then(|i| snap.active_workers[i].workdir.as_deref())
            .unwrap_or("-");
        let runtime = usage.and_then(|u| u.runtime_version.as_deref());
        let client = usage.and_then(|u| u.client_version.as_deref());
        let (versions, version_colors) = if columns.0[2] > 0 {
            let baseline = usage
                .and_then(|u| u.stable_version_at_use.as_deref())
                .or(snap.baseline.as_deref());
            versions::pair(runtime, client, baseline, columns.0[2])
        } else {
            (String::new(), [MUTED; 2])
        };
        let entitlement = snap.entitlement(tenant);
        let quota = match entitlement
            .filter(|_| columns.0[10] > 0)
            .map(|e| (e.remaining_seconds, e.limit_seconds))
        {
            Some((Some(left), Some(total))) => {
                format!("{}/{}", quota_hours(left), quota_hours(total))
            }
            Some((None, Some(total))) => format!("-/{}", quota_hours(total)),
            _ => "-".into(),
        };
        let hardware = key.hourly.map(|rate| format!("${rate:.5}"));
        let resources = if columns.0[19] > 0 {
            session_resources(snap, tenant, session)
        } else {
            String::new()
        };
        let env_name = usage
            .filter(|_| columns.0[12] > 0)
            .and_then(|u| u.execution_env.as_deref());
        let env_label = match (env_name, usage.and_then(|u| u.execution_env_local)) {
            (Some(name), Some(local)) => {
                format!("[{}] {name}", if local { "local" } else { "remote" })
            }
            (name, None) => name.unwrap_or("-").to_owned(),
            (None, Some(_)) => "-".to_owned(),
        };
        let error_cell = usage
            .filter(|_| columns.0[14] > 0)
            .and_then(|u| u.last_error.as_ref())
            .map(|e| format!("{} ago {}", error_age(now, e.at_unix_s), e.message));
        let feedback = if self.page == SessionPage::Accounts {
            accounts::feedback(snap, tenant)
        } else {
            None
        };
        let line = columns.row(
            &account_age(now, entitlement.and_then(|e| e.account_created_at_unix_s)),
            [
                &label,
                &email,
                &versions,
                &tokens,
                cost.as_deref().unwrap_or("-"),
                &route,
                if row.background {
                    "Background · memory extraction"
                } else {
                    usage.and_then(|u| u.last_prompt.as_deref()).unwrap_or("-")
                },
                usage.and_then(|u| u.plan_title.as_deref()).unwrap_or("-"),
                usage
                    .and_then(|u| u.client_os.as_deref())
                    .map(os_label)
                    .unwrap_or("-"),
                dir,
                &quota,
                entitlement.and_then(|e| e.plan.as_deref()).unwrap_or("-"),
                &env_label,
                hardware.as_deref().unwrap_or("-"),
                error_cell.as_deref().unwrap_or("-"),
                // Gateway sessions run here even when EXEC ENV points to a local worker.
                "serverless",
                &build_label(client.filter(|_| columns.0[16] > 0)),
                client_flag(client.filter(|_| columns.0[17] > 0), "main"),
                client_flag(client.filter(|_| columns.0[18] > 0), "au"),
                &resources,
                feedback.as_deref().unwrap_or("-"),
            ],
            width,
            false,
            RowColors {
                status: color,
                route: provider.map_or(MUTED, provider_color),
                versions: version_colors,
                hours: entitlement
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
            },
            usage
                .filter(|_| !row.background)
                .and_then(|u| u.prompt_count),
        );
        if key.selected {
            line.style(Style::default().bg(SELECTION))
        } else {
            line
        }
    }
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

fn error_age(now: u64, at: u64) -> String {
    let seconds = now.saturating_sub(at);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}
