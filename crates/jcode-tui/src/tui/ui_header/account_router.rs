//! Local credential inventory. Rendering never probes credentials or refreshes usage.
use super::*;
#[path = "account_router_inventory.rs"]
mod inventory;
#[path = "account_router_limits.rs"]
pub(in crate::tui) mod limits;
#[path = "openai_key_budget.rs"]
mod openai_key_budget;
use inventory::inventory_lines;
use inventory::load_inventory;
use inventory::remote_inventory_lines;
#[cfg(test)]
pub(crate) use inventory::set_test_logins;
#[cfg(test)]
use inventory::{inline_account_row, priority_row, remaining_bars};

use crate::auth::account_pool::{AccountPool, OAuthLogin, account_key};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static GENERATION: AtomicU64 = AtomicU64::new(0);
static CACHE: OnceLock<Mutex<InventoryCache>> = OnceLock::new();

pub(in crate::tui::ui) fn generation() -> u64 {
    if crate::tui::is_ssh_remote() {
        return 0;
    }
    let _ = cached_inventory();
    GENERATION.load(Ordering::Acquire)
}

#[derive(Clone, Default, PartialEq)]
struct Inventory {
    logins: Vec<OAuthLogin>,
    pool: AccountPool,
    expired: Vec<(&'static str, String)>,
    startup_limits: Vec<(&'static str, crate::usage::AccountUsageSnapshot)>,
    /// Antigravity quota pools from the persisted model catalog, read on the
    /// inventory worker so rendering never touches disk.
    antigravity: Option<AntigravityQuota>,
    openai_key: Option<openai_key_budget::Scope>,
    openai_remaining_usd: Option<f64>,
}

#[derive(Default, PartialEq, Eq, Clone, Debug)]
struct AntigravityQuota {
    email: Option<String>,
    /// (pool label, used per-mille, reset time) per quota pool.
    pools: Vec<(String, u16, Option<String>)>,
}

#[derive(Default)]
// Tests cache per thread (see the test `cached_inventory`) and use only `inventory`.
#[cfg_attr(test, allow(dead_code))]
struct InventoryCache {
    inventory: Arc<Inventory>,
    updated: Option<Instant>,
    refreshing: bool,
    budget: openai_key_budget::Monitor,
    budget_cleared: bool,
}

impl InventoryCache {
    fn snapshot(&self) -> Arc<Inventory> {
        Arc::clone(&self.inventory)
    }

    fn replace_inventory(&mut self, mut inventory: Inventory) -> bool {
        if self.inventory.openai_key == inventory.openai_key {
            inventory.openai_remaining_usd = self.inventory.openai_remaining_usd;
        } else {
            // A different key or month must not inherit an in-flight lookup.
            self.budget_cleared |= self.inventory.openai_remaining_usd.is_some();
            self.budget = Default::default();
        }
        if *self.inventory == inventory {
            return false;
        }
        self.inventory = Arc::new(inventory);
        true
    }

    fn poll_budget(&mut self, scope: openai_key_budget::Scope) -> bool {
        let std::task::Poll::Ready(remaining) = self.budget.poll(scope) else {
            return false;
        };
        if self.inventory.openai_remaining_usd == remaining {
            return false;
        }
        Arc::make_mut(&mut self.inventory).openai_remaining_usd = remaining;
        true
    }
}

/// Only the live client polls. No admin calls from replay, SSH, or layout code.
pub(in crate::tui) fn poll_openai_key_budget(app: &dyn TuiState) -> bool {
    let Some(Ok(mut state)) = CACHE.get().map(Mutex::try_lock) else {
        return false;
    };
    if let Some(scope) = state.inventory.openai_key
        && !crate::tui::is_ssh_remote()
        && (state.inventory.pool.is_member("openai-api", false)
            || app.confirmed_serverless_account_key().as_deref() == Some("openai-api"))
        && state.poll_budget(scope)
    {
        GENERATION.fetch_add(1, Ordering::Release);
        return true;
    }
    std::mem::take(&mut state.budget_cleared)
}

#[cfg(not(test))]
fn cached_inventory() -> Arc<Inventory> {
    let cache = CACHE.get_or_init(Default::default);
    // Held only to swap values, never while accounts load, so waiting is short.
    // An empty list here would hide the accounts until the next generation.
    let mut state = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let inventory = state.snapshot();
    if !state.refreshing
        && state
            .updated
            .is_none_or(|when| when.elapsed() >= Duration::from_secs(2))
    {
        state.refreshing = true;
        // Never read auth files, migrate credentials, or probe on the render thread.
        let spawned = std::thread::Builder::new()
            .name("header-account-inventory".into())
            .spawn(move || {
                // A failed load must still clear `refreshing`, or no refresh runs again.
                let inventory = jcode_tui_style::catch_recoverable_panic(load_inventory);
                let mut state = cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Ok(inventory) = inventory
                    && state.replace_inventory(inventory)
                {
                    GENERATION.fetch_add(1, Ordering::Release);
                }
                state.updated = Some(Instant::now());
                state.refreshing = false;
            });
        if spawned.is_err() {
            state.refreshing = false;
        }
    }
    inventory
}

#[cfg(test)]
thread_local! {
    static TEST_INVENTORY: std::cell::RefCell<Option<Arc<Inventory>>> = const { std::cell::RefCell::new(None) };
}

/// Tests load on the caller's thread and cache per thread: the shared
/// background refresh read whichever home `JCODE_HOME` named at that moment,
/// so one test's saved accounts changed another test's header height.
#[cfg(test)]
fn cached_inventory() -> Arc<Inventory> {
    if let Some(inventory) = TEST_INVENTORY.with(|slot| slot.borrow().clone()) {
        return inventory;
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(Arc<Inventory>, Instant)>> =
            const { std::cell::RefCell::new(None) };
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((inventory, updated)) = cache.as_ref()
            && updated.elapsed() < Duration::from_secs(2)
        {
            return Arc::clone(inventory);
        }
        let inventory = Arc::new(load_inventory());
        if cache.as_ref().is_none_or(|(old, _)| **old != *inventory) {
            GENERATION.fetch_add(1, Ordering::Release);
        }
        *cache = Some((Arc::clone(&inventory), Instant::now()));
        inventory
    })
}

fn masked_identity(email: Option<&str>) -> String {
    let Some((local, domain)) = email.and_then(|email| email.split_once('@')) else {
        return "saved account".into();
    };
    // Do not echo malformed identities or terminal control characters.
    if domain.is_empty() || domain.chars().any(char::is_control) {
        return "saved account".into();
    }
    let chars: Vec<_> = local.chars().filter(|c| !c.is_control()).collect();
    let local = match chars.as_slice() {
        [] => "?".into(),
        [first] | [first, _] => format!("{first}*"),
        [first, .., last] => format!("{first}***{last}"),
    };
    format!("{local}@{domain}")
}

/// A receipt identifies a route, not its present health or a local login.
pub(super) fn replay_row(label: String, selected: bool) -> Line<'static> {
    let mut row = detail(CredentialStatus::Unknown, label, selected);
    inventory::insert_location_glyph(&mut row, inventory::Location::ServerlessOnly);
    row.alignment(Alignment::Left)
}

pub(super) fn lines(
    auth: &AuthStatus,
    active: ActiveCredentialOverrides,
    provider_name: &str,
    selected_label: Option<&str>,
    serving_key: Option<&str>,
    budget: usize,
) -> Vec<Line<'static>> {
    inventory_lines(
        auth,
        active,
        &cached_inventory(),
        provider_name,
        selected_label,
        serving_key,
        budget,
    )
}

/// Rows for a remote (SSH) daemon, built only from its credential-free
/// `AccountUsage` report. `None` until the daemon has answered.
pub(super) fn remote_lines(
    provider_name: &str,
    selected_label: Option<&str>,
    serving_key: Option<&str>,
    budget: usize,
) -> Option<Vec<Line<'static>>> {
    let (anthropic, openai) =
        crate::usage::remote_account_list().or_else(|| serving_key.map(|_| Default::default()))?;
    Some(remote_inventory_lines(
        &anthropic,
        &openai,
        provider_name,
        selected_label,
        serving_key,
        budget,
    ))
}

// Quotas already use the daemon mirror for connected local clients. Resets must
// use the same source rather than an unrelated, process-local endpoint cache.
fn header_account_banked_resets(
    provider: crate::usage::MultiAccountProviderKind,
    label: &str,
) -> Option<crate::usage::AccountBankedResets> {
    if crate::usage::remote_account_usage_received() {
        crate::usage::remote_account_banked_resets(provider, label)
    } else {
        crate::usage::cached_account_banked_resets(provider, label)
    }
}

/// Warmer colors mean less time to spend a reset. Unknown expiry stays blue.
fn banked_expiry_color(expires_at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> Color {
    let Some(expiry) = expires_at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
    else {
        return Color::Rgb(120, 190, 255);
    };
    let remaining = expiry.signed_duration_since(now);
    if remaining <= chrono::Duration::hours(24) {
        Color::Rgb(255, 100, 100)
    } else if remaining <= chrono::Duration::days(3) {
        Color::Rgb(255, 180, 80)
    } else if remaining <= chrono::Duration::days(7) {
        Color::Rgb(230, 210, 100)
    } else {
        Color::Rgb(100, 210, 130)
    }
}

/// Keep expiry separate so a narrow row can still show the claimable count.
fn append_banked_resets(row: &mut Line<'static>, banked: &crate::usage::AccountBankedResets) {
    if banked.available > 0 {
        let noun = if banked.available == 1 {
            "reset"
        } else {
            "resets"
        };
        let style = Style::default().fg(banked_expiry_color(
            banked.expires_at.as_deref(),
            chrono::Utc::now(),
        ));
        row.spans.push(Span::styled(
            format!(" · ↻ {} {noun}", banked.available),
            style,
        ));
        if let Some(left) = banked
            .expires_at
            .as_deref()
            .and_then(inventory::reset_countdown)
        {
            row.spans
                .push(Span::styled(format!(" · exp {left}"), style));
        }
    } else if let Some(left) = banked
        .next_available_at
        .as_deref()
        .and_then(inventory::reset_countdown)
    {
        row.spans.push(Span::styled(
            format!(" · ↻ in {left}"),
            Style::default().fg(dim_color()),
        ));
    }
}

/// Explain missing bars without exposing raw endpoint errors or implying zero usage.
fn usage_status_label(usage: Option<&crate::usage::AccountUsageSnapshot>) -> String {
    match usage {
        None => "limits pending".into(),
        Some(usage) => match usage.error.as_deref() {
            Some(error) if error.contains("429") => {
                match crate::usage::usage_error_retry_at(error).map(crate::usage::format_reset_time)
                {
                    Some(wait) if wait != "now" => format!("usage throttled, retry in {wait}"),
                    _ => "usage throttled, retrying soon".into(),
                }
            }
            Some(error) if error.contains("401") => "usage fetch needs login".into(),
            Some(_) => "usage fetch failed".into(),
            None => "limits not reported".into(),
        },
    }
}

#[cfg(test)]
fn remaining_bar(
    usage: &crate::usage::AccountUsageSnapshot,
    display_used: bool,
) -> Option<Line<'static>> {
    let rows = remaining_bars(usage, display_used);
    if rows.is_empty() {
        return None;
    }
    let mut spans: Vec<_> = rows
        .into_iter()
        .flat_map(inventory::Quota::into_spans)
        .collect();
    if usage.error.is_some() {
        spans.push(Span::styled(
            format!(" · {}", usage_status_label(Some(usage))),
            Style::default().fg(dim_color()),
        ));
    }
    Some(Line::from(spans))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CredentialStatus {
    Available,
    Attention,
    Blocked,
    Unknown,
}

impl From<AuthState> for CredentialStatus {
    fn from(state: AuthState) -> Self {
        match state {
            AuthState::Available => Self::Available,
            AuthState::Expired => Self::Attention,
            AuthState::NotConfigured => Self::Unknown,
        }
    }
}

fn oauth_credential_status(
    expired: bool,
    usage: Option<&crate::usage::AccountUsageSnapshot>,
) -> CredentialStatus {
    if expired {
        return CredentialStatus::Attention;
    }
    let Some(usage) = usage else {
        return CredentialStatus::Unknown;
    };
    if let Some(error) = usage.error.as_deref() {
        // Only an explicit HTTP authentication rejection is conclusive. A
        // timeout, 403 quota-scope denial, or 429 usage-endpoint throttle is not.
        let unauthorized = error == "Usage authentication failed (401)"
            || ["Usage API error (401", "API error (401", "HTTP 401"]
                .iter()
                .filter_map(|prefix| error.strip_prefix(prefix))
                .any(|suffix| suffix.starts_with([' ', ')', ':']) || suffix.is_empty());
        return if unauthorized {
            CredentialStatus::Blocked
        } else {
            CredentialStatus::Unknown
        };
    }
    if usage.exhausted
        || [usage.five_hour_ratio, usage.seven_day_ratio]
            .into_iter()
            .flatten()
            .any(|ratio| ratio == 1.0)
    {
        return CredentialStatus::Blocked;
    }
    if [usage.five_hour_ratio, usage.seven_day_ratio]
        .into_iter()
        .flatten()
        .chain(
            usage
                .additional_windows
                .iter()
                .map(|window| window.usage_ratio),
        )
        .any(|ratio| ratio.is_finite() && (0.0..=1.0).contains(&ratio))
    {
        CredentialStatus::Available
    } else {
        CredentialStatus::Unknown
    }
}

fn detail(state: impl Into<CredentialStatus>, label: String, selected: bool) -> Line<'static> {
    let (dot, color) = match state.into() {
        CredentialStatus::Available => ("●", auth_dot_color(AuthState::Available)),
        CredentialStatus::Attention => ("◐", auth_dot_color(AuthState::Expired)),
        CredentialStatus::Blocked => ("●", rgb(255, 100, 100)),
        CredentialStatus::Unknown => ("○", auth_dot_color(AuthState::NotConfigured)),
    };
    Line::from(vec![
        Span::styled(
            if selected { "> " } else { "  " },
            Style::default().fg(auth_dot_color(AuthState::Available)),
        ),
        Span::styled(dot, Style::default().fg(color)),
        Span::styled(format!(" {label}"), Style::default().fg(dim_color())),
    ])
}

#[cfg(test)]
#[path = "account_router_tests.rs"]
mod tests;
