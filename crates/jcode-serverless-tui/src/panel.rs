// Purpose: Define the ordered Workers and Runtime tabs used by the dashboard.
// Invariants: Keep stable panel indices and tab order for navigation and saved views.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/panel.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-serverless-tui/src/panel.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/onboarding_dash.rs
// ├── crates/jcode-serverless-tui/src/panels.rs
// ├── crates/jcode-serverless-tui/src/panels/runtime_panel.rs
// ├── crates/jcode-serverless-tui/src/replacement.rs
// └── crates/jcode-serverless-tui/src/runtime.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Workers,
    Runtime,
}

impl Panel {
    pub const ALL: [Self; 2] = [Self::Workers, Self::Runtime];

    pub fn tabs(self) -> &'static [&'static str] {
        match self {
            Self::Workers => &[
                "Sessions",
                "Clients",
                "Workers",
                "Tenants",
                "Accounts",
                "Environments",
                "History",
            ],
            Self::Runtime => &[
                "AWS Host",
                "Vault",
                "Auth Proxy",
                "Endpoints",
                "Cost",
                "Onboarding",
            ],
        }
    }
}
