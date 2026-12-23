// Purpose: Resolve saved login email hints for account labels and mask them for display.
// Invariants: Ambiguous, missing or malformed email hints yield an unavailable label without exposing storage keys.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
/// Mask an email for display, e.g. `jeremy@example.com` -> `j***y@example.com`.
pub fn mask_email(email: &str) -> String {
    let trimmed = email.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return trimmed.to_string();
    };
    if local.is_empty() {
        return format!("***@{domain}");
    }
    let mut chars = local.chars();
    let first = chars.next().unwrap_or('*');
    let last = chars.last().unwrap_or(first);
    if local.chars().count() <= 2 {
        format!("{first}*@{domain}")
    } else {
        format!("{first}***{last}@{domain}")
    }
}

/// Render OAuth identity without ever falling back to a storage key.
pub fn masked_account_name(email: Option<&str>) -> String {
    email
        .map(str::trim)
        .filter(|value| {
            value.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && !domain.is_empty()
                    && !domain.contains('@')
                    && !value.contains(char::is_whitespace)
                    && !value.contains(char::is_control)
            })
        })
        .map(mask_email)
        .unwrap_or_else(|| "Email unavailable".into())
}

/// Resolve a local saved login for display only.
pub fn account_display_name(label: &str) -> String {
    // A legacy custom label may exist under both providers. Never guess.
    let accounts = crate::auth::account_pool::oauth_logins();
    let mut matches = accounts.iter().filter(|a| a.label == label);
    let email = matches.next().and_then(|a| a.email.as_deref());
    masked_account_name(email.filter(|_| matches.next().is_none()))
}

pub fn provider_account_name(provider: &str, label: &str) -> String {
    let email = match provider {
        "claude" | "anthropic" => crate::auth::claude::list_accounts()
            .map_or_else(
                |_| {
                    crate::logging::warn("Saved account identity unavailable for display");
                    None
                },
                Some,
            )
            .and_then(|accounts| accounts.into_iter().find(|a| a.label == label)?.email),
        "openai" => crate::auth::codex::list_accounts()
            .map_or_else(
                |_| {
                    crate::logging::warn("Saved account identity unavailable for display");
                    None
                },
                Some,
            )
            .and_then(|accounts| accounts.into_iter().find(|a| a.label == label)?.email),
        _ => None,
    };
    masked_account_name(email.as_deref())
}

#[test]
fn masked_identity_never_falls_back_to_storage_keys() {
    for value in [
        None,
        Some(" "),
        Some("claude-otter"),
        Some("a@b@c"),
        Some("a@bad\ndomain"),
    ] {
        assert_eq!(masked_account_name(value), "Email unavailable");
    }
    assert_eq!(
        masked_account_name(Some("alice@example.org")),
        "a***e@example.org"
    );
    assert_eq!(mask_email("jo@x.dev"), "j*@x.dev");
}
