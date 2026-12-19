// Purpose: Define role keys and defaults, parse overrides and resolve colors against the active palette.
// Invariants: Keep native role colors stable and match explicit overrides in RGB or indexed space before theme adaptation.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/harmony/oklab.rs
// ├── crates/jcode-tui-style/src/palette/buffer_tests.rs
// ├── crates/jcode-tui-style/src/palette/default_palette_is_frozen.rs
// ├── crates/jcode-tui-style/src/palette/light_theme_interaction.rs
// ├── crates/jcode-tui-style/src/palette/named_colors.rs
// ├── crates/jcode-tui-style/src/palette/tests.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/examples/light_bench.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony/generate.rs
// ├── crates/jcode-tui-style/src/harmony/generate/generation.rs
// ├── crates/jcode-tui-style/src/harmony/graph.rs
// ├── crates/jcode-tui-style/src/harmony/measured.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette/buffer_tests.rs
// ├── crates/jcode-tui-style/src/palette/default_palette_is_frozen.rs
// ├── crates/jcode-tui-style/src/palette/light_theme_interaction.rs
// ├── crates/jcode-tui-style/src/palette/named_colors.rs
// ├── crates/jcode-tui-style/src/palette/tests.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui-style/src/theme_mode/tests.rs
// └── crates/jcode-tui/src/tui/ui_tests/palette_topology.rs
//! Fully user-configurable TUI colors.
//!
//! The TUI's colors come from two places:
//!
//! 1. Named semantic roles ([`Role`]) used by `theme.rs` accessors
//!    (`user_color()`, `ai_color()`, ...).
//! 2. Hundreds of ad hoc `rgb(r, g, b)` literals scattered across widgets.
//!
//! Both funnel through this module. Once per frame,
//! [`crate::theme_mode::adapt_buffer_for_display`] rewrites any buffer color
//! that is exactly a role's default onto that role's configured color, and maps
//! ratatui's named colors to the role they conventionally stand for. Ad hoc
//! `rgb(...)` literals carry no role, so they are not configurable: give a shade
//! a role if it needs to follow `/colors`. An unconfigured palette is
//! byte-identical to the historical hard-coded look.
//!
//! Configuration lives in `~/.jcode/config.toml`:
//!
//! ```toml
//! [display.colors]
//! user = "#8ab4f8"
//! ai = "#81c784"
//! accent = "#ba8bff"
//! ```

use ratatui::style::Color;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// A complete set of role colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    entries: [(u8, u8, u8); ALL_ROLES.len()],
    /// Which roles the user explicitly configured. Only overridden roles
    /// participate in literal remapping, so a default palette is a no-op.
    overridden: [bool; ALL_ROLES.len()],
}

impl Default for Palette {
    fn default() -> Self {
        let mut entries = [(0, 0, 0); ALL_ROLES.len()];
        for (slot, role) in entries.iter_mut().zip(ALL_ROLES) {
            *slot = role.default_rgb();
        }
        Self {
            entries,
            overridden: [false; ALL_ROLES.len()],
        }
    }
}

/// Index of `role` within [`ALL_ROLES`].
///
/// A missing role would be a programming error (a variant added without listing
/// it), but this sits on the render path, so it must not panic a live session
/// over a palette lookup. Falling back to index 0 renders one role with another
/// role's color, which is cosmetic; `every_role_is_indexable` catches the
/// mistake in CI instead.
fn index_of(role: Role) -> usize {
    ALL_ROLES
        .iter()
        .position(|candidate| *candidate == role)
        .unwrap_or(0)
}

impl Palette {
    /// RGB for `role`.
    pub fn rgb(&self, role: Role) -> (u8, u8, u8) {
        self.entries[index_of(role)]
    }

    /// Ratatui color for `role`, quantized for 256-color terminals.
    pub fn color(&self, role: Role) -> Color {
        let (r, g, b) = self.rgb(role);
        crate::color::rgb(r, g, b)
    }

    /// Whether the user explicitly set `role`.
    pub fn is_overridden(&self, role: Role) -> bool {
        self.overridden[index_of(role)]
    }

    /// Override `role`.
    pub fn set(&mut self, role: Role, rgb: (u8, u8, u8)) {
        let index = index_of(role);
        self.entries[index] = rgb;
        self.overridden[index] = true;
    }

    /// Whether any role is overridden (fast path guard for remapping).
    pub fn has_overrides(&self) -> bool {
        self.overridden.iter().any(|flag| *flag)
    }

    /// Build a palette from `key = "#rrggbb"` pairs, returning per-entry
    /// errors instead of failing the whole palette so one typo cannot make the
    /// TUI unstyled.
    pub fn from_pairs<'a, I>(pairs: I) -> (Self, Vec<String>)
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let mut palette = Self::default();
        let mut errors = Vec::new();
        for (key, value) in pairs {
            match (Role::from_key(key), parse_hex(value)) {
                (Some(role), Some(rgb)) => palette.set(role, rgb),
                (None, _) => errors.push(format!("unknown color role '{key}'")),
                (Some(role), None) => errors.push(format!(
                    "invalid color '{value}' for '{}' (expected #rrggbb)",
                    role.key()
                )),
            }
        }
        (palette, errors)
    }
}

/// Parse `#rrggbb`, `#rgb`, or a bare `rrggbb` hex string.
pub fn parse_hex(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.trim().trim_start_matches('#');
    // `from_str_radix` failing here just means "not a hex color", which callers
    // surface to the user as an invalid-color message, so the error value itself
    // carries nothing extra.
    let byte = |slice: &str| u8::from_str_radix(slice, 16).ok();
    match hex.len() {
        3 => {
            let mut chars = hex.chars();
            let mut next = || {
                let c = chars.next()?;
                byte(&format!("{c}{c}"))
            };
            Some((next()?, next()?, next()?))
        }
        6 => Some((byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?)),
        _ => None,
    }
}

/// Format an RGB triple as `#rrggbb`.
pub fn to_hex((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

static ACTIVE: RwLock<Option<Palette>> = RwLock::new(None);

/// Lock-free fast path for the per-cell substitution, which sits on the render
/// hot path. Palettes without overrides (the default) must not pay a lock.
static HAS_OVERRIDES: AtomicBool = AtomicBool::new(false);

/// Install the active palette. Called once at startup from config, and again
/// when the user changes colors at runtime.
pub fn set_palette(palette: Palette) {
    // Recover from a poisoned lock rather than silently keeping the old
    // palette: a panic elsewhere must not leave the user's configured colors
    // permanently unapplied for the rest of the session.
    let mut active = ACTIVE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *active = Some(palette);
    drop(active);
    HAS_OVERRIDES.store(palette.has_overrides(), Ordering::Relaxed);
}

/// The active palette.
///
/// Before configuration is loaded this is the built-in palette, which is what
/// every historical call site rendered, so an unconfigured session looks exactly
/// as it always has.
pub fn palette() -> Palette {
    // `unwrap_or_default` here is the built-in palette, not a swallowed error:
    // `None` means "config has not been loaded yet", and the default palette is
    // exactly what every historical call site rendered.
    (*ACTIVE
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner()))
    .unwrap_or_default()
}

/// Avoid locking/copying the palette on the default render path.
pub(crate) fn configured_palette() -> Option<Palette> {
    HAS_OVERRIDES.load(Ordering::Relaxed).then(palette)
}

/// Resolve an override from the original, native-palette color, before light
/// contrast repair can collapse two distinct muted roles to the same ink.
///
/// A color is attributed only when it *is* a role's default (or a named color
/// with a role), so an override can never recolor a color some other role
/// carries. Ad hoc `rgb(...)` literals are unattributed and returned as-is:
/// give a shade a role if it should follow `/colors`.
pub(crate) fn configured_native_color(palette: &Palette, color: Color) -> Option<Color> {
    let rgb = match color {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => crate::color::indexed_to_rgb(index),
        named => {
            let mapped = remap_named_with(palette, named);
            return (mapped != named).then_some(mapped);
        }
    };
    // Only the role whose own default this is may claim it.
    //
    // On a 256-color terminal the default was rendered through `color::rgb`,
    // which quantizes it to an xterm index. Dequantizing that index rarely gives
    // back the original default, so indexed cells are matched in index space
    // instead (#1663). `is_overridden` is checked first so a single override
    // still wins when two defaults share an index.
    let role = ALL_ROLES.iter().copied().find(|role| {
        if !palette.is_overridden(*role) {
            return false;
        }
        let (r, g, b) = role.default_rgb();
        match color {
            Color::Indexed(index) => {
                role.default_rgb() == rgb || crate::color::rgb_to_xterm256(r, g, b) == index
            }
            _ => role.default_rgb() == rgb,
        }
    })?;
    let (r, g, b) = palette.rgb(role);
    Some(crate::color::rgb(r, g, b))
}

/// Resolve a role to a renderable color.
///
/// This deliberately returns the role's *default* color, not the configured
/// one: substitution happens once per frame in
/// [`crate::theme_mode::adapt_buffer_for_display`]. Returning the configured
/// color here would let
/// the same cell be remapped twice (once by the accessor, once by the buffer
/// pass), which compounds the hue/lightness offsets.
pub fn role_color(role: Role) -> Color {
    let (r, g, b) = role.default_rgb();
    crate::color::rgb(r, g, b)
}

/// Map a terminal-named color (`Color::White`, `Color::Red`, ...) onto the
/// configured palette.
///
/// Widgets also use ratatui's named colors, which carry no RGB for literal
/// matching. Named colors are mapped to the semantic role they conventionally
/// stand for, and left untouched when that role is not configured, so default
/// behavior is unchanged.
pub fn remap_named_with(palette: &Palette, color: Color) -> Color {
    let role = match color {
        Color::Red | Color::LightRed => Role::Error,
        Color::Green | Color::LightGreen => Role::Success,
        Color::Yellow | Color::LightYellow => Role::Warning,
        Color::Blue | Color::LightBlue => Role::Info,
        Color::Magenta | Color::LightMagenta => Role::Accent,
        Color::Cyan | Color::LightCyan => Role::HeaderIcon,
        Color::White => Role::AiText,
        Color::Gray | Color::DarkGray => Role::Dim,
        // Used as a panel/inverse background rather than as text.
        Color::Black => Role::UserBg,
        // `Reset` is the terminal's own default and must stay untouched, which
        // is what lets the user's real background show through.
        _ => return color,
    };
    if !palette.is_overridden(role) {
        return color;
    }
    let (r, g, b) = palette.rgb(role);
    crate::color::rgb(r, g, b)
}

/// Maximum perceptual distance (in oklab units) at which a rendered color is
/// considered "an instance of" a role color, for the measurement helper
/// [`role_for_rendered`]. Roughly a same-hue family match.
const FAMILY_RADIUS: f32 = 0.16;

/// Which role a rendered color belongs to, if any.
///
/// Measurement only, for tooling that attributes *rendered frames* back to
/// roles. Measuring which roles actually cover and touch each other on screen is
/// what [`crate::harmony::graph`] needs, and hard-coding that layout by hand
/// would encode an assumption about the UI instead of an observation of it. It
/// is not on the render path and never applies an override.
pub fn role_for_rendered(color: Color) -> Option<Role> {
    let rgb = match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => crate::color::indexed_to_rgb(index),
        _ => return None,
    };
    let source = crate::harmony::oklab::Oklab::from_rgb(rgb);
    let mut best: Option<(f32, Role)> = None;
    for role in ALL_ROLES.iter().copied() {
        let distance = source.distance(crate::harmony::oklab::Oklab::from_rgb(role.default_rgb()));
        if distance <= FAMILY_RADIUS && best.is_none_or(|(previous, _)| distance < previous) {
            best = Some((distance, role));
        }
    }
    best.map(|(_, role)| role)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod buffer_tests;

#[cfg(test)]
mod light_theme_interaction;

#[cfg(test)]
mod named_colors;

#[cfg(test)]
mod default_palette_is_frozen;
