// Purpose: Compare respected terminal palettes with deliberately hostile examples and assess role coverage.
// Invariants: Use fixed RGB fixtures and the same dark background for all calibration comparisons.
// Outbound module/file tree:
// crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// └── crates/jcode-tui-style/src/palette.rs
// Inbound consuming file tree:
// crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// └── crates/jcode-tui-style/src/harmony/generate/generation.rs
use super::*;
use crate::palette::parse_hex;

const DARK_BG: (u8, u8, u8) = (18, 18, 18);

fn build(pairs: &[(Role, &str)]) -> Palette {
    let mut palette = Palette::default();
    for (role, hex) in pairs {
        palette.set(*role, parse_hex(hex).expect("test palettes use valid hex"));
    }
    palette
}

pub(super) fn solarized_dark() -> Palette {
    build(&[
        (Role::User, "#268bd2"),
        (Role::Ai, "#859900"),
        (Role::Accent, "#6c71c4"),
        (Role::System, "#d33682"),
        (Role::Info, "#2aa198"),
        (Role::Success, "#859900"),
        (Role::Warning, "#b58900"),
        (Role::Error, "#dc322f"),
        (Role::AiText, "#93a1a1"),
        (Role::UserText, "#eee8d5"),
        (Role::Dim, "#586e75"),
        (Role::UserBg, "#073642"),
        (Role::SelectionBg, "#073642"),
    ])
}

pub(super) fn gruvbox_dark() -> Palette {
    build(&[
        (Role::User, "#83a598"),
        (Role::Ai, "#b8bb26"),
        (Role::Accent, "#d3869b"),
        (Role::System, "#fe8019"),
        (Role::Info, "#8ec07c"),
        (Role::Success, "#b8bb26"),
        (Role::Warning, "#fabd2f"),
        (Role::Error, "#fb4934"),
        (Role::AiText, "#ebdbb2"),
        (Role::UserText, "#fbf1c7"),
        (Role::Dim, "#665c54"),
        (Role::UserBg, "#3c3836"),
        (Role::SelectionBg, "#504945"),
    ])
}

pub(super) fn dracula() -> Palette {
    build(&[
        (Role::User, "#8be9fd"),
        (Role::Ai, "#50fa7b"),
        (Role::Accent, "#bd93f9"),
        (Role::System, "#ff79c6"),
        (Role::Info, "#8be9fd"),
        (Role::Success, "#50fa7b"),
        (Role::Warning, "#f1fa8c"),
        (Role::Error, "#ff5555"),
        (Role::AiText, "#f8f8f2"),
        (Role::UserText, "#f8f8f2"),
        (Role::Dim, "#6272a4"),
        (Role::UserBg, "#282a36"),
        (Role::SelectionBg, "#44475a"),
    ])
}

pub(super) fn nord() -> Palette {
    build(&[
        (Role::User, "#81a1c1"),
        (Role::Ai, "#a3be8c"),
        (Role::Accent, "#b48ead"),
        (Role::System, "#d08770"),
        (Role::Info, "#88c0d0"),
        (Role::Success, "#a3be8c"),
        (Role::Warning, "#ebcb8b"),
        (Role::Error, "#bf616a"),
        (Role::AiText, "#eceff4"),
        (Role::UserText, "#e5e9f0"),
        (Role::Dim, "#4c566a"),
        (Role::UserBg, "#3b4252"),
        (Role::SelectionBg, "#434c5e"),
    ])
}

/// Every role a barely-different shade of mud: unreadable and indistinct.
pub(super) fn all_mud() -> Palette {
    build(&[
        (Role::User, "#4a4438"),
        (Role::Ai, "#4b4536"),
        (Role::Accent, "#494339"),
        (Role::System, "#484338"),
        (Role::Info, "#484237"),
        (Role::Success, "#4a4539"),
        (Role::Warning, "#4b4437"),
        (Role::Error, "#494338"),
        (Role::AiText, "#4a4438"),
        (Role::UserText, "#4a4539"),
    ])
}

/// Maximum-saturation colors at scattered hues: readable but jarring.
pub(super) fn neon_chaos() -> Palette {
    build(&[
        (Role::User, "#ff00ff"),
        (Role::Ai, "#00ff00"),
        (Role::Accent, "#ffff00"),
        (Role::System, "#00ffff"),
        (Role::Info, "#ff8000"),
        (Role::Success, "#0000ff"),
        (Role::Warning, "#ff0080"),
        (Role::Error, "#80ff00"),
    ])
}

fn score(palette: &Palette) -> u8 {
    analyze(palette, DARK_BG).score
}

#[test]
fn respected_community_palettes_all_score_well() {
    for (name, palette) in [
        ("solarized dark", solarized_dark()),
        ("gruvbox dark", gruvbox_dark()),
        ("dracula", dracula()),
        ("nord", nord()),
    ] {
        let report = analyze(&palette, DARK_BG);
        assert!(
            report.score >= 60,
            "{name} is a widely loved palette but scored {} ({:?})",
            report.score,
            report.top_findings(3)
        );
    }
}

#[test]
fn hostile_palettes_score_far_below_good_ones() {
    let worst_good = [
        score(&solarized_dark()),
        score(&gruvbox_dark()),
        score(&dracula()),
        score(&nord()),
    ]
    .into_iter()
    .min()
    .expect("non-empty");

    for (name, palette) in [("all mud", all_mud()), ("neon chaos", neon_chaos())] {
        let bad = score(&palette);
        assert!(
            bad + 10 <= worst_good,
            "{name} scored {bad}, too close to the worst good palette ({worst_good})"
        );
    }
}

#[test]
fn an_unreadable_palette_is_ranked_below_a_merely_garish_one() {
    // Ordering matters more than absolute numbers: text you cannot read is
    // a worse failure than text that clashes.
    assert!(
        score(&all_mud()) < score(&neon_chaos()),
        "unreadable ({}) should rank below garish ({})",
        score(&all_mud()),
        score(&neon_chaos())
    );
}

#[test]
fn every_role_is_covered_by_at_least_one_criterion() {
    // A role nobody scores is a role users can silently break. Each role
    // must appear in readability (all roles) and, if semantic, in the
    // must-distinguish pairs.
    let mut broken = Palette::default();
    for role in ALL_ROLES.iter().copied() {
        // Make this role maximally wrong and confirm the score notices.
        let mut palette = Palette::default();
        palette.set(
            role,
            if role.is_background() {
                (255, 0, 255)
            } else {
                (19, 19, 19)
            },
        );
        let degraded = analyze(&palette, DARK_BG).score;
        let baseline = analyze(&Palette::default(), DARK_BG).score;
        if degraded >= baseline {
            broken.set(role, (0, 0, 0));
        }
    }
    assert!(
        !broken.has_overrides(),
        "some roles can be broken without lowering the score"
    );
}
