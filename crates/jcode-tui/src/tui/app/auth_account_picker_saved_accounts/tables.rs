// Purpose: Dispatch login picker keys and render saved-account tables for Claude and OpenAI.
// Invariants: Mark window and default selections independently and pad tables using Unicode display widths.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: crossterm [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
use super::*;

impl App {
    pub(crate) fn handle_login_picker_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> anyhow::Result<()> {
        use crate::tui::login_picker::OverlayAction;

        let action = {
            let Some(picker_cell) = self.login_picker_overlay.as_ref() else {
                return Ok(());
            };
            let mut picker = picker_cell.borrow_mut();
            picker.handle_overlay_key(code, modifiers)?
        };

        match action {
            OverlayAction::Continue => {}
            OverlayAction::Close => {
                self.login_picker_overlay = None;
            }
            OverlayAction::Execute(provider) => {
                self.login_picker_overlay = None;
                self.start_login_provider(provider);
            }
        }
        Ok(())
    }

    pub(crate) fn render_openai_accounts_markdown(&self) -> String {
        let accounts = crate::auth::codex::list_accounts().unwrap_or_default();
        let window_label = self.window_account_label("openai");
        let default_label = super::window_account::stored_default_label("openai");
        let now_ms = chrono::Utc::now().timestamp_millis();

        if accounts.is_empty() {
            return "OpenAI Accounts: none configured\n\n\
                 Use /accounts openai add to add another account, or /login openai to refresh the active one."
                .to_string();
        }

        let headers = ["Account", "Email", "Status", "ChatGPT Account ID", "Use"];
        let mut rows: Vec<[String; 5]> = Vec::new();
        for account in &accounts {
            let status = match account.expires_at {
                Some(expires_at) if expires_at > now_ms => "valid",
                Some(_) => "expired",
                None => "valid",
            };
            let email = account
                .email
                .as_deref()
                .map(mask_email)
                .unwrap_or_else(|| "unknown".to_string());
            let account_id = account.account_id.as_deref().unwrap_or("unknown");
            let active_mark = scope_mark(
                window_label.as_deref() == Some(&account.label),
                default_label.as_deref() == Some(&account.label),
            );
            rows.push([
                account.label.clone(),
                email,
                status.to_string(),
                account_id.to_string(),
                active_mark.to_string(),
            ]);
        }

        let mut lines = vec!["OpenAI Accounts:".to_string(), String::new()];
        lines.extend(format_account_table(&headers, &rows));
        lines.push(String::new());
        lines.push("## ChatGPT OAuth API-equivalent usage".to_string());
        lines.push("Today is since local midnight. Lifetime is recorded Jcode usage, not your subscription bill or all ChatGPT activity.".to_string());
        for account in &accounts {
            lines.push(String::new());
            lines.push(format!(
                "### OpenAI · {}",
                crate::auth::account_store::masked_account_name(account.email.as_deref())
            ));
            for (label, value) in
                crate::provider_activity::openai_oauth_usage_summary(&account.label)
            {
                lines.push(format!("- **{label}:** {value}"));
            }
        }

        lines.push(String::new());
        lines.push(
            "Commands: /accounts switch <label> (this window), /accounts default <label> (new windows), /accounts openai add, /accounts openai remove <label>"
                .to_string(),
        );

        lines.join("\n")
    }

    pub(crate) fn render_anthropic_accounts_markdown(&self) -> String {
        let accounts = crate::auth::claude::list_accounts().unwrap_or_default();
        let window_label = self.window_account_label("claude");
        let default_label = super::window_account::stored_default_label("claude");
        let now_ms = chrono::Utc::now().timestamp_millis();

        if accounts.is_empty() {
            return "Anthropic Accounts: none configured\n\n\
                 Use /accounts claude add to add another account, or /login claude to refresh the active one."
                .to_string();
        }

        let headers = ["Provider", "Email", "Status", "Use", "Subscription"];
        let mut rows: Vec<_> = Vec::new();
        for account in &accounts {
            let mark = scope_mark(
                window_label.as_deref() == Some(&account.label),
                default_label.as_deref() == Some(&account.label),
            );
            let status = if account.expires > now_ms {
                "valid"
            } else {
                "expired"
            };
            let email = crate::auth::account_store::masked_account_name(account.email.as_deref());
            let sub = account.subscription_type.as_deref().unwrap_or("unknown");
            let account_use = anthropic_account_use(account.subscription_type.as_deref());
            let sub = if mark.is_empty() {
                sub.to_string()
            } else {
                format!("{sub} ({mark})")
            };
            rows.push([
                "Claude".into(),
                email,
                status.to_string(),
                account_use.to_string(),
                sub,
            ]);
        }

        let mut lines = vec!["Anthropic Accounts:".to_string(), String::new()];
        lines.extend(format_account_table(&headers, &rows));
        lines.push(String::new());
        lines.push(
            "Commands: /accounts switch <label> (this window), /accounts default <label> (new windows), /accounts claude add, /accounts claude remove <label>, /accounts claude cli <label> on|off (Claude Code CLI, the default, or native API)"
                .to_string(),
        );

        lines.join("\n")
    }
}

/// "this window", "default", or both, for account tables.
fn scope_mark(is_window: bool, is_default: bool) -> &'static str {
    match (is_window, is_default) {
        (true, true) => "this window, default",
        (true, false) => "this window",
        (false, true) => "default",
        (false, false) => "",
    }
}

fn format_account_table<const N: usize>(headers: &[&str; N], rows: &[[String; N]]) -> Vec<String> {
    let mut widths = [0usize; N];
    for (i, h) in headers.iter().enumerate() {
        widths[i] = unicode_width::UnicodeWidthStr::width(*h);
    }
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(unicode_width::UnicodeWidthStr::width(cell.as_str()));
        }
    }

    let render_row = |cells: &[String; N]| -> String {
        let mut parts: Vec<String> = Vec::with_capacity(N);
        for (i, cell) in cells.iter().enumerate() {
            let pad =
                widths[i].saturating_sub(unicode_width::UnicodeWidthStr::width(cell.as_str()));
            parts.push(format!("{}{}", cell, " ".repeat(pad)));
        }
        format!("  {}", parts.join("  ").trim_end())
    };

    let header_cells: [String; N] = std::array::from_fn(|i| headers[i].to_string());
    let mut lines = vec![render_row(&header_cells)];
    for row in rows {
        lines.push(render_row(row));
    }
    lines
}
