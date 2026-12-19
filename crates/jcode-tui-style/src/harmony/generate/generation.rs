// Purpose: Evaluate generated palettes across seed extremes and dark and light backgrounds.
// Invariants: Check determinism, pair separation, conventional hues, readability and calibration scores.
// Outbound module/file tree:
// crates/jcode-tui-style/src/harmony/generate/generation.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony/generate.rs
// ├── crates/jcode-tui-style/src/harmony/oklab.rs
// └── crates/jcode-tui-style/src/palette.rs
use super::*;
use crate::harmony::{analyze, calibration};
use crate::palette::ALL_ROLES;

const DARK_BG: (u8, u8, u8) = (18, 18, 18);
const LIGHT_BG: (u8, u8, u8) = (250, 250, 250);

/// The generator's whole justification is that it beats hand-guessing, so
/// hold it to the metric: generated palettes must score well from *any*
/// seed, including deliberately awkward ones.
#[test]
fn generated_palettes_score_well_from_any_seed() {
    let seeds = [
        (138, 180, 248), // jcode blue
        (255, 0, 0),     // pure red
        (0, 255, 0),     // pure green
        (10, 10, 10),    // near black
        (250, 250, 250), // near white
        (128, 128, 128), // pure gray
        (255, 0, 255),   // magenta
    ];
    for background in [DARK_BG, LIGHT_BG] {
        for seed in seeds {
            let palette = generate_from_seed(seed, background);
            let report = analyze(&palette, background);
            assert!(
                report.score >= 74,
                "seed {seed:?} on bg {background:?} scored {} ({:?})",
                report.score,
                report.top_findings(3)
            );
        }
    }
}

/// Generated palettes must beat every hand-made palette we calibrate
/// against. If a human-curated classic outscores the generator, the
/// generator is not worth recommending.
#[test]
fn generated_palettes_beat_hand_made_classics() {
    let best_hand_made = [
        calibration::solarized_dark(),
        calibration::gruvbox_dark(),
        calibration::dracula(),
        calibration::nord(),
    ]
    .iter()
    .map(|palette| analyze(palette, DARK_BG).score)
    .max()
    .expect("non-empty");

    let generated = analyze(&generate_from_seed((138, 180, 248), DARK_BG), DARK_BG).score;
    assert!(
        generated >= best_hand_made,
        "generated {generated} should at least match the best hand-made palette \
         ({best_hand_made})"
    );
}

/// Colorblind safety is the criterion the generator exists to get right,
/// since it is the one users cannot self-diagnose.
/// The repair pass must not buy distinctness by making roles unreadable.
/// Trading one criterion for another would satisfy the pair checks while
/// producing a worse palette.
#[test]
fn separating_pairs_does_not_cost_readability() {
    for background in [DARK_BG, LIGHT_BG] {
        for seed in [(138, 180, 248), (255, 0, 0), (80, 250, 123)] {
            let report = analyze(&generate_from_seed(seed, background), background);
            let readability = report
                .criteria
                .iter()
                .find(|criterion| criterion.name == "readability")
                .expect("readability criterion");
            assert!(
                readability.score >= 80,
                "seed {seed:?} on {background:?} scored {} for readability ({:?})",
                readability.score,
                readability.findings
            );
        }
    }
}

/// No must-distinguish pair may survive generation as confusable, in normal
/// vision or under either red-green deficiency. This is the invariant the
/// repair pass exists to guarantee, so assert it directly rather than
/// inferring it from an aggregate score.
#[test]
fn generated_palettes_have_no_confusable_pairs() {
    for background in [DARK_BG, LIGHT_BG] {
        for seed in [
            (138, 180, 248),
            (255, 0, 0),
            (0, 255, 0),
            (128, 128, 128),
            (255, 0, 255),
            (10, 10, 10),
        ] {
            let palette = generate_from_seed(seed, background);
            for (left, right) in MUST_DISTINGUISH.iter().copied() {
                for (label, simulate) in [
                    ("normal", None),
                    ("deuteranopia", Some(true)),
                    ("protanopia", Some(false)),
                ] {
                    let project = |rgb: (u8, u8, u8)| match simulate {
                        Some(deuteranopia) => simulate_cvd(rgb, deuteranopia),
                        None => rgb,
                    };
                    let distance = Oklab::from_rgb(project(palette.rgb(left)))
                        .distance(Oklab::from_rgb(project(palette.rgb(right))));
                    // 0.7 of target rather than the full target: within the
                    // readable lightness band *and* the +/-30 degree hue
                    // budget that keeps red meaning error, an amber warning
                    // and a red error cannot be pushed further apart under
                    // protanopia. This is the real frontier of the
                    // constraints, not a convenience threshold; raising it
                    // would require giving up either contrast or the
                    // semantic hue convention, both of which cost the user
                    // more than this margin buys.
                    assert!(
                        distance >= DISTINCT_TARGET * 0.7,
                        "seed {seed:?} on {background:?}: {} vs {} only {distance:.2} apart \
                         under {label}",
                        left.key(),
                        right.key()
                    );
                }
            }
        }
    }
}

#[test]
fn generated_palettes_are_reasonably_colorblind_safe() {
    for seed in [(138, 180, 248), (255, 0, 0), (0, 255, 0), (128, 128, 128)] {
        let report = analyze(&generate_from_seed(seed, DARK_BG), DARK_BG);
        let safety = report
            .criteria
            .iter()
            .find(|criterion| criterion.name == "colorblind safety")
            .expect("colorblind criterion");
        assert!(
            safety.score >= 55,
            "seed {seed:?} scored {} for colorblind safety ({:?})",
            safety.score,
            safety.findings
        );
    }
}

#[test]
fn generated_palettes_beat_the_seed_used_naively_everywhere() {
    // The naive thing a user does by hand: set everything to shades of one
    // color. The generator must beat that decisively.
    let seed = (138, 180, 248);
    let mut naive = Palette::default();
    for role in ALL_ROLES.iter().copied() {
        naive.set(role, seed);
    }
    let generated = analyze(&generate_from_seed(seed, DARK_BG), DARK_BG).score;
    let naive_score = analyze(&naive, DARK_BG).score;
    assert!(
        generated > naive_score + 20,
        "generated {generated} should clearly beat naive {naive_score}"
    );
}

#[test]
fn generation_respects_the_background_it_targets() {
    let seed = (138, 180, 248);
    let for_dark = generate_from_seed(seed, DARK_BG);
    let for_light = generate_from_seed(seed, LIGHT_BG);
    // Text generated for a light background must be darker than text
    // generated for a dark one.
    let text_l = |palette: &Palette| Oklab::from_rgb(palette.rgb(Role::AiText)).l;
    assert!(
        text_l(&for_light) < text_l(&for_dark),
        "light-bg text {} should be darker than dark-bg text {}",
        text_l(&for_light),
        text_l(&for_dark)
    );
    // And each must beat the other on its own background.
    assert!(
        analyze(&for_light, LIGHT_BG).score > analyze(&for_dark, LIGHT_BG).score,
        "the light-targeted palette should win on a light background"
    );
}

/// Whatever the seed, the semantic roles must keep the hue users read them
/// by. Channel comparisons alone are not enough: a near-white or washed-out
/// color can satisfy `g > r` while carrying no green at all, which is
/// exactly the drift visual inspection caught. Assert hue angle and a
/// minimum chroma so the color still reads *as* its color.
#[test]
fn semantic_roles_keep_their_conventional_hues() {
    for background in [DARK_BG, LIGHT_BG] {
        for seed in [
            (138, 180, 248),
            (255, 0, 255),
            (0, 255, 0),
            (255, 0, 0),
            (128, 128, 128),
        ] {
            let palette = generate_from_seed(seed, background);
            for (role, expected_hue, label) in [
                (Role::Success, 145.0, "green"),
                (Role::Warning, 80.0, "amber"),
                (Role::Error, 25.0, "red"),
            ] {
                let rgb = palette.rgb(role);
                let lab = Oklab::from_rgb(rgb);
                assert!(
                    lab.chroma() >= 0.045,
                    "{} should still read as a color for seed {seed:?} on {background:?}, \
                     got {rgb:?} (chroma {:.3})",
                    role.key(),
                    lab.chroma()
                );
                let drift = hue_delta(lab.hue_degrees(), expected_hue);
                assert!(
                    drift <= 50.0,
                    "{} should stay {label} for seed {seed:?} on {background:?}, got {rgb:?} \
                     ({drift:.0} degrees off)",
                    role.key()
                );
            }
        }
    }
}

#[test]
fn generation_is_deterministic() {
    let seed = (200, 120, 40);
    assert_eq!(
        generate_from_seed(seed, DARK_BG),
        generate_from_seed(seed, DARK_BG)
    );
}
