// Purpose: Build the provider, account, tool, skill and folder rows.
// Invariants: Hide the provider label until the provider is known.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/secondary.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
use super::account_router;
use super::fit_header_lines;
use super::provider_label::ActiveCredentialOverrides;
use crate::auth::AuthStatus;
use crate::tui::ui::{TuiState, dim_color};
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

pub(super) fn abbreviate_home(path: &str) -> String {
    if let Some(home) = jcode_env::home_dir() {
        let home_str = home.display().to_string();
        if path == home_str {
            return "~".to_string();
        }
        if let Some(rest) = path.strip_prefix(&home_str)
            && rest.starts_with(std::path::is_separator)
        {
            return format!("~{}", rest);
        }
    }
    path.to_string()
}

#[cfg(test)]
pub(crate) fn build_header_lines(app: &dyn TuiState, width: u16) -> Vec<Line<'static>> {
    let auth = app.auth_status();
    let active = ActiveCredentialOverrides::from_app(app);
    fit_header_lines(
        build_header_lines_with_auth(app, width, &auth, active),
        width,
    )
}

/// Provider used to mark the active account row. Wrapper runtimes such as
/// serverless report their own name, so fall back to the model's provider.
pub(super) fn router_provider_name(app: &dyn TuiState) -> String {
    let name = app.provider_name();
    if jcode_provider_core::parse_provider_hint(&name).is_some() {
        return name;
    }
    if name.eq_ignore_ascii_case("serverless") {
        let family = crate::provider::provider_for_model(&app.provider_model());
        let credential = family
            .and_then(jcode_provider_core::parse_provider_hint)
            .and_then(|p| app.active_dual_credential(p));
        if credential.is_none()
            || (credential == Some(crate::auth::ActiveCredential::OAuth)
                && app.startup_oauth_account_label().is_none())
        {
            // Keep inventory visible, but never guess the gateway's active row
            // from a local default login or from the model name alone.
            return name;
        }
    }
    crate::provider::provider_for_model(&app.provider_model())
        .map(str::to_string)
        .unwrap_or(name)
}

pub(in crate::tui::ui) fn inline_account_router_lines(
    app: &dyn TuiState,
    width: u16,
    destination: Option<&str>,
) -> Vec<Line<'static>> {
    // Historical notices are not permission to load the viewer's inventory.
    if app.is_replay() {
        return Vec::new();
    }
    fit_header_lines(
        account_router_lines(
            app,
            &app.auth_status(),
            ActiveCredentialOverrides::from_app(app),
            destination,
            width,
        ),
        width,
    )
}

fn account_router_lines(
    app: &dyn TuiState,
    auth: &AuthStatus,
    active: ActiveCredentialOverrides,
    destination: Option<&str>,
    width: u16,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let budget = usize::from(width.saturating_sub(1));
    let align = Alignment::Left;
    let current = app.confirmed_serverless_account_key();
    let serving_key = destination.or(current.as_deref());
    let provider = router_provider_name(app);
    let label = app.startup_oauth_account_label();
    let (provider, label) = match serving_key {
        Some("openai-api") => ("openai", None),
        Some("anthropic-api") => ("claude", None),
        key => key
            .and_then(|key| key.split_once(':'))
            .map(|(family, label)| (family, Some(label)))
            .unwrap_or((provider.as_str(), label.as_deref())),
    };
    // Local startup inventory uses saved metadata only. SSH must never present
    // this machine's credentials as the remote server's inventory.
    let (login_heading, auth_lines) = if let Some(host) = crate::tui::ssh_remote_host() {
        // The native protocol reports the active route, not a complete remote
        // credential inventory. Do not render the laptop's (or an empty)
        // inventory as if it described providers configured on the server.
        // Only the daemon's credential-free OAuth account report is shown.
        match account_router::remote_lines(provider, label, serving_key, budget) {
            Some(lines) if !lines.is_empty() => (
                format!("Account router on {host} · /account to manage · /login to add"),
                lines,
            ),
            _ => (format!("/login to authenticate on {host}"), Vec::new()),
        }
    } else {
        (
            "Account router · /account to manage · /login to add credential".to_string(),
            account_router::lines(auth, active, provider, label, serving_key, budget),
        )
    };
    lines.push(
        Line::from(Span::styled(
            login_heading,
            Style::default().fg(dim_color()),
        ))
        .alignment(align),
    );
    for line in auth_lines {
        lines.push(line.alignment(align));
    }

    lines
}

pub(super) fn build_header_lines_with_auth(
    app: &dyn TuiState,
    width: u16,
    auth: &AuthStatus,
    active: ActiveCredentialOverrides,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = Vec::new();
    let align = ratatui::layout::Alignment::Left;
    let w = width as usize;

    lines.extend(account_router_lines(app, auth, active, None, width));

    let mcps = app.mcp_servers();
    if !mcps.is_empty() {
        const MAX_MCPS: usize = 4;
        let shown: Vec<String> = mcps
            .iter()
            .take(MAX_MCPS)
            .map(|(name, count)| {
                if *count > 0 {
                    format!("{} ({} tools)", name, count)
                } else {
                    format!("{} (…)", name)
                }
            })
            .collect();
        let mut mcp_text = format!("mcp: {}", shown.join(", "));
        if mcps.len() > MAX_MCPS {
            mcp_text.push_str(&format!(" +{} more", mcps.len() - MAX_MCPS));
        }
        if mcp_text.width() > w {
            mcp_text = format!("mcp: {} servers", mcps.len());
        }
        lines.push(
            Line::from(Span::styled(mcp_text, Style::default().fg(dim_color()))).alignment(align),
        );
    }

    let skills = app.available_skills();
    if !skills.is_empty() {
        const MAX_SKILLS: usize = 6;
        let shown: Vec<String> = skills
            .iter()
            .take(MAX_SKILLS)
            .map(|s| format!("/{}", s))
            .collect();
        let mut skills_text = format!("skills: {}", shown.join(" "));
        if skills.len() > MAX_SKILLS {
            skills_text.push_str(&format!(" +{} more", skills.len() - MAX_SKILLS));
        }
        if skills_text.width() > w {
            skills_text = format!("skills: {} loaded", skills.len());
        }
        lines.push(
            Line::from(Span::styled(skills_text, Style::default().fg(dim_color())))
                .alignment(align),
        );
    }

    if let Some(dir) = app.working_dir() {
        let display_dir = abbreviate_home(&dir);
        let mut text = display_dir;
        if let Some(branch) = app.git_branch() {
            let with_branch = format!("{} ({})", text, branch);
            if with_branch.width() <= w {
                text = with_branch;
            }
        }
        lines.push(
            Line::from(Span::styled(text, Style::default().fg(dim_color()))).alignment(align),
        );
    }

    lines.push(Line::from(""));
    lines
}
