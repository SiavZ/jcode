// Purpose: Define the jcode account actions for login, status, manage and logout.
// Invariants: Actions carry flags only and never read credentials.
// Outbound module/file tree:
// src/cli/args/account.rs
// └── external: clap [runtime]
use clap::Subcommand;

#[derive(Subcommand, Debug)]
pub(crate) enum AccountCommand {
    /// Open browser-based device authorization and wait for plan activation
    Login {
        /// Do not open a browser automatically; print the public approval URL instead
        #[arg(long, alias = "headless")]
        no_browser: bool,
    },
    /// Show canonical account, plan, and usage status from /v1/me
    Status {
        /// Emit JSON instead of human-readable output
        #[arg(long)]
        json: bool,
    },
    /// Open the public Jcode account management page
    Manage,
    /// Revoke the current key when reachable, then securely clear local state
    Logout,
}
