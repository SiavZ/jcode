//! Purpose: Expose terminal input and QR presentation helpers to login clients.
//! Invariants: Keep terminal interaction in the client and re-export the indented CLI QR presenter.
//! Outbound module/file tree:
//! crates/jcode-terminal-prompt/src/lib.rs
//! ├── crates/jcode-terminal-prompt/src/qr.rs
//! └── crates/jcode-terminal-prompt/src/secret.rs
//! Inbound consuming file tree:
//! crates/jcode-terminal-prompt/src/lib.rs
//! ├── crates/jcode-base/tests/login_qr_integration.rs
//! ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
//! ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
//! ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
//! ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
//! ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
//! ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
//! ├── crates/jcode-tui/src/tui/app/commands_remote.rs
//! ├── src/cli/commands/pair.rs
//! ├── src/cli/login.rs
//! └── src/cli/login/scriptable/start.rs
#![cfg_attr(not(test), deny(unsafe_code))]
//! Terminal login presentation for jcode clients.
//!
//! Masked secret entry and Unicode QR rendering are interactive terminal
//! concerns, so they live here rather than in the shared runtime. The CLI wires
//! them into `jcode_base::auth::login_ui` at startup. Test with
//! `justrust test -p jcode-terminal-prompt`.

pub mod qr;
pub mod secret;

pub use secret::read_secret_line;

/// Indented QR section for the CLI login presenter. Shown automatically when
/// no local browser will open, otherwise only with `JCODE_SHOW_LOGIN_QR`.
pub use qr::indented_section as qr_indented_section;
