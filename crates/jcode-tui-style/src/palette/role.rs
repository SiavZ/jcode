// Purpose: Name the semantic color roles and give each its config key and built-in default color.
// Invariants: List every role once in ALL_ROLES in declaration order and keep each default equal to the historical hard-coded color.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette/role.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-style/src/palette/role.rs
// ├── crates/jcode-tui-style/src/palette.rs
// └── crates/jcode-tui/src/tui/ui_tests/rendering.rs
//! The semantic color roles: their names, config keys and built-in defaults.

/// A semantic color slot in the TUI.
///
/// Every role has a built-in default equal to the historical hard-coded value,
/// so adding a role never changes the default look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// User message text accent.
    User,
    /// Assistant message accent.
    Ai,
    /// Tool row label color.
    Tool,
    /// Clickable file paths.
    FileLink,
    /// Low-emphasis text (hints, separators).
    Dim,
    /// Primary brand accent (headers, highlights).
    Accent,
    /// System / harness notices.
    System,
    /// Queued-prompt indicator.
    Queued,
    /// ASAP-priority indicator.
    Asap,
    /// Pending / not-yet-run indicator.
    Pending,
    /// User message foreground text.
    UserText,
    /// User message panel background.
    UserBg,
    /// Assistant message foreground text.
    AiText,
    /// Header session icon.
    HeaderIcon,
    /// Header model/agent name.
    HeaderName,
    /// Header session id.
    HeaderSession,
    /// Success / additions.
    Success,
    /// Warnings.
    Warning,
    /// Errors / deletions.
    Error,
    /// Informational highlights.
    Info,
    /// Borders and rules.
    Border,
    /// Selected row background.
    SelectionBg,
}

/// All roles, in declaration order. Used by `/colors` listings and harmony
/// analysis so a new role is automatically covered by both.
pub const ALL_ROLES: &[Role] = &[
    Role::User,
    Role::Ai,
    Role::Tool,
    Role::FileLink,
    Role::Dim,
    Role::Accent,
    Role::System,
    Role::Queued,
    Role::Asap,
    Role::Pending,
    Role::UserText,
    Role::UserBg,
    Role::AiText,
    Role::HeaderIcon,
    Role::HeaderName,
    Role::HeaderSession,
    Role::Success,
    Role::Warning,
    Role::Error,
    Role::Info,
    Role::Border,
    Role::SelectionBg,
];

impl Role {
    /// Stable config key (also the `/colors` name).
    pub const fn key(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Ai => "ai",
            Role::Tool => "tool",
            Role::FileLink => "file_link",
            Role::Dim => "dim",
            Role::Accent => "accent",
            Role::System => "system",
            Role::Queued => "queued",
            Role::Asap => "asap",
            Role::Pending => "pending",
            Role::UserText => "user_text",
            Role::UserBg => "user_bg",
            Role::AiText => "ai_text",
            Role::HeaderIcon => "header_icon",
            Role::HeaderName => "header_name",
            Role::HeaderSession => "header_session",
            Role::Success => "success",
            Role::Warning => "warning",
            Role::Error => "error",
            Role::Info => "info",
            Role::Border => "border",
            Role::SelectionBg => "selection_bg",
        }
    }

    /// Look up a role by its config key (case/separator insensitive).
    pub fn from_key(key: &str) -> Option<Role> {
        let normalized = key.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        ALL_ROLES
            .iter()
            .copied()
            .find(|role| role.key() == normalized)
    }

    /// Built-in default RGB, matching jcode's historical hard-coded palette.
    pub const fn default_rgb(self) -> (u8, u8, u8) {
        match self {
            Role::User => (138, 180, 248),
            Role::Ai => (129, 199, 132),
            Role::Tool => (120, 120, 120),
            Role::FileLink => (180, 200, 255),
            Role::Dim => (80, 80, 80),
            Role::Accent => (186, 139, 255),
            Role::System => (255, 170, 220),
            Role::Queued => (255, 193, 7),
            Role::Asap => (110, 210, 255),
            Role::Pending => (140, 140, 140),
            Role::UserText => (245, 245, 255),
            Role::UserBg => (35, 40, 50),
            Role::AiText => (220, 220, 215),
            Role::HeaderIcon => (120, 210, 230),
            Role::HeaderName => (190, 210, 235),
            Role::HeaderSession => (255, 255, 255),
            Role::Success => (100, 200, 100),
            Role::Warning => (255, 200, 100),
            Role::Error => (255, 100, 100),
            Role::Info => (140, 180, 255),
            Role::Border => (100, 100, 110),
            Role::SelectionBg => (60, 60, 80),
        }
    }

    /// Whether this role is used as a background. Backgrounds are graded on
    /// different harmony criteria than foreground text.
    pub const fn is_background(self) -> bool {
        matches!(self, Role::UserBg | Role::SelectionBg)
    }
}
