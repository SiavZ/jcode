// Purpose: Check role key uniqueness, hex parsing, partial configuration errors and exact default matching.
// Invariants: Retain valid overrides after input errors and exercise quantized default matching separately.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette/tests.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/palette.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn every_role_has_a_unique_key_and_roundtrips() {
    let mut keys = std::collections::HashSet::new();
    for role in ALL_ROLES.iter().copied() {
        assert!(keys.insert(role.key()), "duplicate key {}", role.key());
        assert_eq!(Role::from_key(role.key()), Some(role));
        // Accept the friendlier dashed/uppercase spellings too.
        assert_eq!(Role::from_key(&role.key().replace('_', "-")), Some(role));
    }
}

/// `index_of` falls back instead of panicking on the render path, so the
/// invariant it relies on is enforced here.
#[test]
fn every_role_is_indexable() {
    for (expected, role) in ALL_ROLES.iter().copied().enumerate() {
        assert_eq!(
            index_of(role),
            expected,
            "{} must be listed in ALL_ROLES at its own index",
            role.key()
        );
    }
}

#[test]
fn parses_hex_in_common_spellings() {
    assert_eq!(parse_hex("#8ab4f8"), Some((138, 180, 248)));
    assert_eq!(parse_hex("8AB4F8"), Some((138, 180, 248)));
    assert_eq!(parse_hex("#fff"), Some((255, 255, 255)));
    assert_eq!(parse_hex("#12345"), None);
    assert_eq!(parse_hex("nope"), None);
}

#[test]
fn default_palette_matches_historical_values() {
    let palette = Palette::default();
    assert_eq!(palette.rgb(Role::User), (138, 180, 248));
    assert!(!palette.has_overrides());
}

/// The contract, in one place: only a color that *is* a role's default is
/// attributed to that role. Ad hoc shades carry no role and are left alone,
/// which is the trade this design makes: configurable means role-tagged.
#[test]
fn only_exact_role_defaults_follow_an_override() {
    let mut palette = Palette::default();
    palette.set(Role::Warning, (80, 220, 120));
    let (r, g, b) = Role::Warning.default_rgb();
    assert_eq!(
        configured_native_color(&palette, Color::Rgb(r, g, b)),
        Some(crate::color::rgb(80, 220, 120))
    );
    // An amber shade near the warning default is a plain literal, not the role.
    assert_eq!(
        configured_native_color(&palette, Color::Rgb(200, 150, 70)),
        None
    );
    // An unconfigured palette attributes nothing, so the default frame is
    // untouched.
    assert_eq!(
        configured_native_color(&Palette::default(), Color::Rgb(r, g, b)),
        None
    );
}

/// On a 256-color terminal a role default reaches the buffer as the
/// quantized xterm index, which rarely dequantizes back to the default.
/// The override must still be applied (#1663).
#[test]
fn quantized_role_defaults_follow_an_override() {
    let mut overridden = 0;
    for role in ALL_ROLES.iter().copied() {
        let mut palette = Palette::default();
        palette.set(role, (1, 2, 3));
        let (r, g, b) = role.default_rgb();
        let quantized = Color::Indexed(crate::color::rgb_to_xterm256(r, g, b));
        assert_eq!(
            configured_native_color(&palette, quantized),
            Some(crate::color::rgb(1, 2, 3)),
            "{} override dropped for its quantized default",
            role.key()
        );
        overridden += 1;
    }
    assert_eq!(overridden, ALL_ROLES.len());
    // Unconfigured palettes still attribute nothing.
    let (r, g, b) = Role::Warning.default_rgb();
    assert_eq!(
        configured_native_color(
            &Palette::default(),
            Color::Indexed(crate::color::rgb_to_xterm256(r, g, b))
        ),
        None
    );
}

#[test]
fn from_pairs_reports_errors_without_dropping_valid_entries() {
    let (palette, errors) = Palette::from_pairs([
        ("accent", "#ff0000"),
        ("bogus", "#00ff00"),
        ("ai", "not-a-color"),
    ]);
    assert_eq!(palette.rgb(Role::Accent), (255, 0, 0));
    assert_eq!(palette.rgb(Role::Ai), Role::Ai.default_rgb());
    assert_eq!(errors.len(), 2);
}
