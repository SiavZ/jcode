// Purpose: Mark whether a credential is on this machine, in the serverless vault or in both.
// Invariants: An unknown vault inventory is not an empty vault.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_inventory/location.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-tui/src/tui/ui_header/account_router.rs
use super::*;
/// Env var the serverless client sets to the account-pool keys it uploaded
/// to the runtime vault (`claude:<label>`, `anthropic-api`, `gemini`, ...).
use crate::serverless_client::SERVERLESS_VAULT_KEYS_ENV;

/// Where a credential lives when a serverless runtime is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui::ui::header::account_router) enum Location {
    /// Only on this machine; the runtime cannot use it.
    LocalOnly,
    /// Only in the runtime vault.
    ServerlessOnly,
    /// On this machine and uploaded to the runtime vault.
    Both,
}

impl Location {
    pub(in crate::tui::ui::header::account_router) fn glyph(self) -> &'static str {
        match self {
            Self::LocalOnly => "⌂",
            Self::ServerlessOnly => "☁",
            Self::Both => "⇅",
        }
    }
}

/// Uploaded vault keys, or `None` when detached or inventory is unreadable.
pub(super) fn serverless_vault_keys() -> Option<Vec<String>> {
    let attached = jcode_env::var(crate::serverless_client::SERVERLESS_GRANT_ENV)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    if !attached {
        return None;
    }
    decode_vault_inventory(jcode_env::var(SERVERLESS_VAULT_KEYS_ENV))
}

fn decode_vault_inventory(raw: Result<String, std::env::VarError>) -> Option<Vec<String>> {
    match raw {
        Ok(raw) => Some(parse_vault_keys(&raw)),
        Err(std::env::VarError::NotPresent) => Some(Vec::new()),
        // Unknown inventory: do not label every local credential as local-only.
        Err(std::env::VarError::NotUnicode(_)) => None,
    }
}

pub(in crate::tui::ui::header::account_router) fn parse_vault_keys(raw: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for key in raw.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

pub(super) fn vault_key_label(key: &str) -> String {
    match key.split_once(':') {
        Some((provider, label)) => {
            let provider = if provider == "claude" {
                "anthropic"
            } else {
                provider
            };
            format!("{provider:<9} {label}")
        }
        None => match key.strip_suffix("-api") {
            Some(provider) => format!("{provider:<9} API key"),
            None => key.to_string(),
        },
    }
}

/// Replace the status dot with the location glyph, keeping the dot's color so
/// the glyph carries health (color) and location (shape).
pub(in crate::tui::ui::header::account_router) fn insert_location_glyph(
    line: &mut Line<'static>,
    location: Location,
) {
    // Fold the glyph into the dot span (same color) so the identity stays at
    // span index 2, which priority dimming, quota inlining and fitting rely on.
    if let Some(dot) = line.spans.get_mut(1) {
        dot.content = location.glyph().into();
    }
}

#[cfg(test)]
mod location_tests {
    use super::*;

    #[test]
    fn unknown_vault_inventory_is_not_an_empty_vault() {
        use std::env::VarError;
        assert_eq!(
            decode_vault_inventory(Err(VarError::NotPresent)),
            Some(vec![])
        );
        assert_eq!(
            decode_vault_inventory(Err(VarError::NotUnicode("invalid".into()))),
            None
        );
    }

    #[test]
    fn vault_keys_parse_dedup_and_trim() {
        assert_eq!(
            parse_vault_keys(" claude:a, anthropic-api,,claude:a ,gemini"),
            vec!["claude:a", "anthropic-api", "gemini"]
        );
    }

    #[test]
    fn location_glyph_replaces_dot_and_keeps_color() {
        let mut line = detail(AuthState::Available, "anthropic API key".into(), false);
        let dot_color = line.spans[1].style.fg;
        insert_location_glyph(&mut line, Location::Both);
        assert_eq!(line.spans[1].content, "⇅");
        assert_eq!(line.spans[1].style.fg, dot_color);
        assert!(line.spans[2].content.contains("anthropic"));
        assert_eq!(vault_key_label("claude:work"), "anthropic work");
        assert_eq!(vault_key_label("openai-api"), "openai    API key");
    }
}
