// Purpose: Split CLI arguments and resolve the effective permission mode from instance overrides.
// Invariants: Preserve quoted and escaped arguments and fall back to restrictive permissions for unknown modes.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// └── crates/jcode-provider-claude-code-runtime/src/settings_tests.rs
/// Permission modes the CLI understands. Anything else falls back to restrictive
/// `default`, never the configured omitted-setting bypass default.
pub const PERMISSION_MODES: &[&str] = &[
    "default",
    "acceptEdits",
    "bypassPermissions",
    "plan",
    "auto",
    "dontAsk",
];

/// Normalize a configured permission mode (case-insensitive match).
pub fn normalize_permission_mode(raw: &str) -> &'static str {
    let raw = raw.trim();
    PERMISSION_MODES
        .iter()
        .find(|mode| mode.eq_ignore_ascii_case(raw))
        .copied()
        .unwrap_or("default")
}

/// Instance arguments override the global mode for both startup and tool replies.
pub fn effective_permission_mode(configured: &str, args: &[String]) -> &'static str {
    let mut mode = normalize_permission_mode(configured);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--permission-mode" {
            mode = normalize_permission_mode(args.next().map(String::as_str).unwrap_or(""));
        } else if let Some(value) = arg.strip_prefix("--permission-mode=") {
            mode = normalize_permission_mode(value);
        } else if arg == "--dangerously-skip-permissions" {
            mode = "bypassPermissions";
        }
    }
    mode
}

/// Shell-like split of user launch args (whitespace, single and double quotes,
/// backslash escapes outside single quotes).
pub fn parse_launch_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    current.push(c);
                }
            }
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => {
                if c.is_whitespace() {
                    if in_token {
                        out.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_token = true;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                    in_token = true;
                } else {
                    current.push(c);
                    in_token = true;
                }
            }
        }
    }
    if in_token {
        out.push(current);
    }
    out
}
