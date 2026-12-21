// Purpose: Manage panel focus, keyboard navigation and the shared dashboard frame.
// Invariants: Navigation stays within the selected panel. Socket-only peers do not count as live sessions.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/admin.rs
// ├── crates/jcode-serverless-tui/src/aws.rs
// ├── crates/jcode-serverless-tui/src/billing.rs
// ├── crates/jcode-serverless-tui/src/cost.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/history.rs
// ├── crates/jcode-serverless-tui/src/idle.rs
// ├── crates/jcode-serverless-tui/src/onboarding.rs
// ├── crates/jcode-serverless-tui/src/onboarding_dash.rs
// ├── crates/jcode-serverless-tui/src/panel.rs
// ├── crates/jcode-serverless-tui/src/panels.rs
// ├── crates/jcode-serverless-tui/src/runtime.rs
// ├── crates/jcode-serverless-tui/src/sandbox.rs
// ├── crates/jcode-serverless-tui/src/session_columns.rs
// ├── crates/jcode-serverless-tui/src/snapshot.rs
// ├── crates/jcode-serverless-tui/src/sources.rs
// ├── crates/jcode-serverless-tui/src/transcript.rs
// ├── crates/jcode-serverless-tui/src/widgets.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// └── external: std [runtime]
//! `jcode-serverless-tui`: Terminal operator dashboard for the Jcode Serverless Runtime.
//!
//! Mirrors `jr-ops-tui` and `jcode-telemetry-dashboard` in layout, keybindings,
//! rounded panels, tabbed titles, and `jcode-tui-style` palette.
#![deny(unsafe_code)]

mod demo;
mod panels;
mod sources;
pub use demo::demo_snapshot;
pub use panels::{draw, dump};
use panels::{draw_cached, dump_frame};
pub use sources::load_admin_token;

mod admin;
use admin::admin_get;
mod aws;
use aws::AwsHostStatus;
mod billing;
mod cost;
mod idle;
mod onboarding;
mod onboarding_dash;
use onboarding::onboarding_lines;
mod runtime;
mod sandbox;
mod session_columns;
mod snapshot;
use snapshot::Snapshot;
mod transcript;
#[cfg(test)]
use session_columns::session_lines;
mod history;
mod widgets;

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use jcode_serverless::gateway::{
    ConnectedClientSnapshot, GatewayStatusSnapshot, HostResources, MemoryProfile, TurnSnapshot,
    VaultTenantSummary, WorkerSnapshot,
};
use ratatui::backend::TestBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::{Frame, Terminal};
use std::io::IsTerminal;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use widgets::*;

const SPINNER_TICK: Duration = Duration::from_millis(150);

const HELP: &str = "Jcode Serverless Runtime Dashboard (jcode-serverless-tui)

  jcode-serverless-tui [--gateway URL]   live dashboard (default http://127.0.0.1:8788)
  jcode-serverless-tui --logs [-f]      print gateway logs via the admin API (no AWS login)
  jcode-serverless-tui --sandbox        read-only sandbox dashboard (jcode-sandbox-tui)
  jcode-serverless-tui --demo            run with realistic demo telemetry
  jcode-serverless-tui --dump [WxH]      print one frame as plain text and exit (default 120x34)

Keys: tab panel · left/right tab · up/down row · enter view session · z zoom · u accounts · e environments · r refresh · q quit";

mod panel;
pub use panel::Panel;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub focus: Panel,
    pub tabs: [usize; Panel::ALL.len()],
    pub cursor: [usize; Panel::ALL.len()],
    pub zoom: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            focus: Panel::Workers,
            tabs: [0; Panel::ALL.len()],
            cursor: [0; Panel::ALL.len()],
            zoom: false,
        }
    }
}

impl View {
    fn focus_step(&mut self, by: isize) {
        let n = Panel::ALL.len() as isize;
        self.focus = Panel::ALL[(self.focus as isize + by).rem_euclid(n) as usize];
    }

    fn tab_step(&mut self, by: isize) {
        let i = self.focus as usize;
        let n = self.focus.tabs().len() as isize;
        self.tabs[i] = (self.tabs[i] as isize + by).rem_euclid(n) as usize;
        self.cursor[i] = 0;
    }

    fn move_cursor(&mut self, by: isize) {
        let c = &mut self.cursor[self.focus as usize];
        *c = c.saturating_add_signed(by);
    }

    /// Returns false to quit, true to continue. Sets `refresh` if `r` pressed.
    fn on_key(&mut self, code: KeyCode, mods: KeyModifiers, refresh: &mut bool) -> bool {
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return false,
            KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => return false,
            KeyCode::Tab => self.focus_step(1),
            KeyCode::BackTab => self.focus_step(-1),
            KeyCode::Left | KeyCode::Char('h') => self.tab_step(-1),
            KeyCode::Right | KeyCode::Char('l') => self.tab_step(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Char('u') => {
                self.focus = Panel::Workers;
                self.tabs[0] = if self.tabs[0] == 4 { 0 } else { 4 };
            }
            KeyCode::Char('e') => {
                self.focus = Panel::Workers;
                self.tabs[0] = if self.tabs[0] == 5 { 0 } else { 5 };
            }
            KeyCode::Char('z') => self.zoom = !self.zoom,
            KeyCode::Char('r') => *refresh = true,
            _ => {}
        }
        true
    }
}

#[derive(Clone, Default)]
pub struct DashboardState {
    pub gateway_url: String,
    pub demo: bool,
    snapshot: Option<Arc<Snapshot>>,
    history: Arc<history::Saved>,
    billing: billing::Report,
    pub aws_host: Option<AwsHostStatus>,
    pub last_error: Option<String>,
    /// One-shot message (e.g. a failed session view), cleared on the next key.
    pub notice: Option<String>,
    pub last_fetch_unix_s: u64,
    pub poll_count: u64,
}

fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn panel_block(panel: Panel, view: &View) -> Block<'static> {
    let focused = view.focus == panel;
    let active_tab = view.tabs[panel as usize];
    let mut title_spans = Vec::new();
    for (idx, label) in panel.tabs().iter().enumerate() {
        if idx > 0 {
            title_spans.push(s(" · ", FAINT));
        }
        if idx == active_tab {
            title_spans.push(bold(*label, if focused { ACCENT } else { HEADER }));
        } else {
            title_spans.push(s(*label, MUTED));
        }
    }
    card(title_spans, focused)
}

fn card(title: Spans, focused: bool) -> Block<'static> {
    let mut title_spans = vec![s(" ", BORDER)];
    title_spans.extend(title);
    title_spans.push(s(" ", BORDER));
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { ACCENT } else { BORDER }))
        .title(Line::from(title_spans))
}

impl DashboardState {
    fn status_pill(&self) -> Spans {
        if self.demo {
            pill("Demo", Tone::Warn)
        } else if self.snapshot.is_some() {
            if self.last_error.is_some() {
                pill("Stale", Tone::Warn)
            } else {
                pill(
                    if self.poll_count.is_multiple_of(2) {
                        "Online"
                    } else {
                        "Online ·"
                    },
                    Tone::Ok,
                )
            }
        } else if self.poll_count == 0 {
            pill("Connecting", Tone::Dim)
        } else {
            pill("Offline", Tone::Bad)
        }
    }

    fn status_age(&self, row: &mut Spans) {
        if !self.demo && self.last_fetch_unix_s > 0 {
            let age = now_unix_s().saturating_sub(self.last_fetch_unix_s);
            if self.last_error.is_some() {
                row.push(s(format!("  ·  last good status {age}s ago"), WARN));
            } else {
                row.push(s(format!("  ·  live 1s ({age}s)"), FAINT));
            }
        }
    }
}

fn render_header(frame: &mut Frame, area: Rect, state: &DashboardState) {
    let w = area.width.saturating_sub(2) as usize;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(Line::from(vec![
            s(" ", BORDER),
            bold("Jcode Serverless Runtime", HEADER),
            s(" ", BORDER),
        ]));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut row1 = state.status_pill();
    row1.push(s("  ", INK));
    row1.push(s(state.gateway_url.clone(), MUTED));
    if let Some(snap) = &state.snapshot {
        if let Some(version) = snap
            .runtime_semver
            .as_deref()
            .and_then(semver_label)
            .or_else(|| semver_label(&snap.version))
        {
            row1.push(s("  ·  Runtime ", FAINT));
            row1.push(bold(format!("v{version}"), ACCENT));
        }
        if let Some(updated_at) = snap.binary_updated_at_unix_s {
            let ago = now_unix_s().saturating_sub(updated_at);
            row1.push(s(format!(" (updated {} ago)", fmt_uptime(ago)), MUTED));
        }
    }
    state.status_age(&mut row1);

    let mut row2: Spans = Vec::new();
    if let Some(note) = &state.notice {
        row2.push(s(note.clone(), WARN));
    } else if let Some(snap) = &state.snapshot {
        let ok = snap.total_turns.saturating_sub(snap.failed_turns);
        let ok_pct = percentage(ok, snap.total_turns).unwrap_or(100);
        let active_sessions = snap.live_count;
        row2.push(s("uptime ", MUTED));
        row2.push(bold(fmt_uptime(snap.uptime_secs), INK));
        row2.push(s("  ·  sessions ", MUTED));
        row2.push(bold(active_sessions.to_string(), ACCENT));
        row2.push(s("  ·  clients ", MUTED));
        row2.push(bold(snap.connected_clients.len().to_string(), GOOD));
        row2.push(s("  ·  workers ", MUTED));
        row2.push(bold(snap.active_workers.len().to_string(), ACCENT));
        row2.push(s("  ·  turns ", MUTED));
        row2.push(bold(
            format!("{}/{}", snap.active_turns, snap.total_turns),
            INK,
        ));
        row2.push(s("  ·  tenants ", MUTED));
        row2.push(bold(snap.tenants_seen.to_string(), INK));
        row2.push(s("  ·  success ", MUTED));
        row2.extend(limit_bar(ok_pct, 10));
    } else if let Some(err) = &state.last_error {
        row2.push(s(format!("error: {err}"), BAD));
    } else {
        row2.push(s("waiting for gateway status…", MUTED));
    }

    let lines = vec![fit_line(row1, w), fit_line(row2, w)];
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Socket peers in the Clients tab do not identify an actual runtime session.
fn live_session_keys(snap: &GatewayStatusSnapshot) -> impl Iterator<Item = (&str, &str)> {
    snap.active_workers
        .iter()
        .map(|c| (c.tenant_id.as_str(), c.session_id.as_str()))
        .chain(
            snap.connected_clients
                .iter()
                .filter(|c| !c.session_id.starts_with("sock:"))
                .map(|c| (c.tenant_id.as_str(), c.session_id.as_str())),
        )
        .chain(
            snap.working_sessions
                .iter()
                .flatten()
                .map(|(t, s)| (t.as_str(), s.as_str())),
        )
}

#[cfg(test)]
fn live_sessions(snap: &GatewayStatusSnapshot) -> std::collections::BTreeSet<(&str, &str)> {
    live_session_keys(snap).collect()
}

fn render_footer(frame: &mut Frame, area: Rect, view: &View) {
    let w = area.width as usize;
    let zoom_label = if view.zoom { "unzoom" } else { "zoom" };
    let line = fit_line(
        vec![
            bold("u", HEADER),
            s(" accounts · ", MUTED),
            bold("e", HEADER),
            s(" env · ", MUTED),
            bold("tab", HEADER),
            s(" panel · ", MUTED),
            bold("h/l", HEADER),
            s(" tab · ", MUTED),
            bold("j/k", HEADER),
            s(" row · ", MUTED),
            bold("z", HEADER),
            s(format!(" {zoom_label} · "), MUTED),
            bold("r", HEADER),
            s(" refresh · ", MUTED),
            bold("q", HEADER),
            s(" quit", MUTED),
        ],
        w,
    );
    frame.render_widget(Paragraph::new(line), area);
}

fn tenant_age(snapshot: &Snapshot, tenant: &str) -> String {
    let created = snapshot
        .entitlement(tenant)
        .and_then(|e| e.account_created_at_unix_s);
    account_age(now_unix_s(), created)
}

use runtime::run as main;

#[cfg(test)]
#[path = "dashboard_tests.rs"]
mod tests;
