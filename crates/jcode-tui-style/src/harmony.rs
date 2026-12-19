// Purpose: Combine palette criteria into a weighted score, grade and ranked findings for a supplied or active background.
// Invariants: Only critical criteria can pull the weighted mean toward the weakest score.
// Outbound module/file tree:
// crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony/generate.rs
// ├── crates/jcode-tui-style/src/harmony/graph.rs
// ├── crates/jcode-tui-style/src/harmony/measured.rs
// ├── crates/jcode-tui-style/src/harmony/oklab.rs
// ├── crates/jcode-tui-style/src/palette.rs
// └── crates/jcode-tui-style/src/theme_mode.rs
// Inbound consuming file tree:
// crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/examples/light_bench.rs
// ├── crates/jcode-tui-style/src/harmony/calibration.rs
// ├── crates/jcode-tui-style/src/harmony/generate/generation.rs
// ├── crates/jcode-tui-style/src/lib.rs
// └── crates/jcode-tui-style/src/palette/default_palette_is_frozen.rs
//! Objective palette-harmony measurement.
//!
//! "Does this palette look good?" is subjective, but most of what makes a
//! terminal palette feel *wrong* is measurable. This module scores a
//! [`Palette`](crate::palette::Palette) on independent, individually
//! explainable criteria and reports both a 0-100 score and the specific
//! offenders, so `/colors harmony` can tell a user what to fix rather than
//! just grading them.
//!
//! Criteria (each 0-100, then weighted):
//!
//! - **Readability**: APCA-style lightness contrast of every foreground role
//!   against the terminal background. Unreadable text is the single worst
//!   palette failure, so it carries the most weight.
//! - **Distinctness**: minimum perceptual (oklab) distance between roles that
//!   must be told apart at a glance (`success`/`error`, `user`/`ai`, ...).
//!   Colors that collide destroy the palette's information value.
//! - **Hue harmony**: how well the hues fit a recognized color-theory
//!   relationship (analogous / complementary / triadic / split-complementary)
//!   rather than being scattered arbitrarily around the wheel.
//! - **Chroma coherence**: saturation consistency. Mixing neon and pastel in
//!   one palette reads as unintentional.
//! - **Colorblind safety**: distinctness re-measured under deuteranopia and
//!   protanopia simulation, which catches the classic red/green failure.
//!
//! All math is in Oklab, a perceptually uniform space, so "distance" and
//! "lightness" match what the eye actually reports.

use crate::palette::Palette;
#[cfg(test)]
use crate::palette::{ALL_ROLES, Role};

mod criteria;
pub(crate) mod oklab;
pub use criteria::Criterion;
use criteria::{chroma_coherence, colorblind_safety, distinctness, hue_harmony, readability};
pub use oklab::Oklab;

mod generate;
pub mod graph;
mod measured;
pub use generate::generate_from_seed;
pub use graph::{Topology, adjacent_separation, hue_concentration};
use measured::{neighbour_separation, visual_variety};

/// A full harmony report for a palette.
#[derive(Debug, Clone, PartialEq)]
pub struct HarmonyReport {
    /// Weighted overall score, 0-100.
    pub score: u8,
    /// Best-fitting color-theory scheme for the palette's hues.
    pub scheme: &'static str,
    pub criteria: Vec<Criterion>,
}

impl HarmonyReport {
    /// A short verbal grade for the overall score.
    pub fn grade(&self) -> &'static str {
        match self.score {
            90..=100 => "excellent",
            75..=89 => "good",
            60..=74 => "fair",
            40..=59 => "poor",
            _ => "broken",
        }
    }

    /// Highest-value fixes across all criteria, worst criterion first.
    pub fn top_findings(&self, limit: usize) -> Vec<String> {
        let mut criteria: Vec<&Criterion> = self
            .criteria
            .iter()
            .filter(|criterion| !criterion.findings.is_empty())
            .collect();
        criteria.sort_by_key(|criterion| criterion.score);
        criteria
            .iter()
            .flat_map(|criterion| criterion.findings.iter().cloned())
            .take(limit)
            .collect()
    }
}

/// Score `palette` against the given background lightness.
///
/// `background` is the terminal background color; dark and light terminals
/// legitimately need different palettes, so readability is always judged
/// against the real background rather than an assumed black.
pub fn analyze(palette: &Palette, background: (u8, u8, u8)) -> HarmonyReport {
    let criteria = vec![
        readability(palette, background),
        distinctness(palette),
        hue_harmony(palette).0,
        chroma_coherence(palette),
        colorblind_safety(palette),
        visual_variety(palette),
        neighbour_separation(palette),
    ];
    let scheme = hue_harmony(palette).1;

    let total_weight: f32 = criteria.iter().map(|criterion| criterion.weight).sum();
    let weighted: f32 = criteria
        .iter()
        .map(|criterion| criterion.score as f32 * criterion.weight)
        .sum();
    // Only hard usability failures pull the overall score toward the worst
    // dimension. Taste criteria (hue scheme, chroma spread) contribute through
    // the weighted mean only, so a deliberately unconventional but perfectly
    // usable palette still scores well.
    let worst_critical = criteria
        .iter()
        .filter(|criterion| criterion.critical)
        .map(|criterion| criterion.score as f32)
        .fold(f32::MAX, f32::min);
    let score = if total_weight > 0.0 {
        let mean = weighted / total_weight;
        if worst_critical.is_finite() {
            (0.75 * mean + 0.25 * worst_critical).round() as u8
        } else {
            mean.round() as u8
        }
    } else {
        0
    };

    HarmonyReport {
        score,
        scheme,
        criteria,
    }
}

/// Convenience wrapper: analyze the active palette against the active theme's
/// conventional background.
pub fn analyze_active() -> HarmonyReport {
    let background = if crate::theme_mode::is_light_theme() {
        (255, 255, 255)
    } else {
        (18, 18, 18)
    };
    analyze(&crate::palette::palette(), background)
}

#[cfg(test)]
mod tests {
    use super::criteria::hue_delta;
    use super::*;

    const DARK_BG: (u8, u8, u8) = (18, 18, 18);

    #[test]
    fn oklab_round_trips_within_one_step() {
        for rgb in [
            (0, 0, 0),
            (255, 255, 255),
            (138, 180, 248),
            (255, 193, 7),
            (35, 40, 50),
        ] {
            let back = Oklab::from_rgb(rgb).to_rgb();
            for (a, b) in [(rgb.0, back.0), (rgb.1, back.1), (rgb.2, back.2)] {
                assert!(
                    (a as i16 - b as i16).abs() <= 1,
                    "round trip drifted: {rgb:?} -> {back:?}"
                );
            }
        }
    }

    #[test]
    fn oklab_lightness_orders_colors_as_the_eye_does() {
        let black = Oklab::from_rgb((0, 0, 0)).l;
        let gray = Oklab::from_rgb((128, 128, 128)).l;
        let white = Oklab::from_rgb((255, 255, 255)).l;
        assert!(black < gray && gray < white);
        // Perceptual, not linear: mid-gray should read near the middle.
        assert!((0.4..0.7).contains(&gray), "mid gray lightness was {gray}");
    }

    #[test]
    fn hue_is_stable_for_saturated_primaries() {
        let red = Oklab::from_rgb((255, 0, 0)).hue_degrees();
        let green = Oklab::from_rgb((0, 255, 0)).hue_degrees();
        let blue = Oklab::from_rgb((0, 0, 255)).hue_degrees();
        assert!(hue_delta(red, green) > 60.0);
        assert!(hue_delta(green, blue) > 60.0);
        assert!(hue_delta(red, blue) > 60.0);
    }

    #[test]
    fn default_palette_is_at_least_reasonable() {
        let report = analyze(&Palette::default(), DARK_BG);
        assert!(
            report.score >= 55,
            "default palette scored {} ({:?})",
            report.score,
            report.top_findings(5)
        );
    }

    #[test]
    fn unreadable_palette_is_flagged_by_readability() {
        let mut palette = Palette::default();
        // Near-black text on a dark terminal.
        for role in [Role::UserText, Role::AiText, Role::Accent, Role::Info] {
            palette.set(role, (20, 20, 22));
        }
        let report = analyze(&palette, DARK_BG);
        let readability = report
            .criteria
            .iter()
            .find(|criterion| criterion.name == "readability")
            .expect("readability criterion");
        assert!(
            readability.score < 60,
            "expected low readability, got {}",
            readability.score
        );
        assert!(!readability.findings.is_empty());
        assert!(report.score < 75);
    }

    #[test]
    fn colliding_semantic_roles_are_flagged_by_distinctness() {
        let mut palette = Palette::default();
        palette.set(Role::Success, (200, 60, 60));
        palette.set(Role::Error, (205, 62, 62));
        let report = analyze(&palette, DARK_BG);
        let distinctness = report
            .criteria
            .iter()
            .find(|criterion| criterion.name == "distinctness")
            .expect("distinctness criterion");
        assert!(distinctness.score < 80);
        assert!(
            distinctness
                .findings
                .iter()
                .any(|finding| finding.contains("success") && finding.contains("error")),
            "expected a success/error finding, got {:?}",
            distinctness.findings
        );
    }

    #[test]
    fn red_green_pairs_are_flagged_for_colorblind_users() {
        let mut palette = Palette::default();
        // A pure red/green pair: clearly distinct to trichromats, not to others.
        palette.set(Role::Success, (0, 200, 0));
        palette.set(Role::Error, (200, 120, 0));
        let report = analyze(&palette, DARK_BG);
        let safety = report
            .criteria
            .iter()
            .find(|criterion| criterion.name == "colorblind safety")
            .expect("colorblind criterion");
        assert!(
            !safety.findings.is_empty(),
            "expected a colorblind finding for a red/green pair"
        );
    }

    #[test]
    fn a_deliberately_harmonious_palette_beats_a_random_one() {
        // Analogous, evenly saturated, all readable on dark.
        let mut tuned = Palette::default();
        for (role, rgb) in [
            (Role::User, (120, 170, 245)),
            (Role::Ai, (120, 215, 200)),
            (Role::Accent, (150, 150, 250)),
            (Role::Info, (110, 190, 240)),
            (Role::Success, (120, 210, 160)),
            (Role::Warning, (240, 200, 120)),
            (Role::Error, (245, 130, 140)),
        ] {
            tuned.set(role, rgb);
        }

        // Scattered hues, wildly mixed saturation, some unreadable.
        let mut chaotic = Palette::default();
        for (role, rgb) in [
            (Role::User, (255, 0, 255)),
            (Role::Ai, (60, 60, 62)),
            (Role::Accent, (0, 255, 0)),
            (Role::Info, (128, 90, 20)),
            (Role::Success, (0, 40, 255)),
            (Role::Warning, (30, 30, 35)),
            (Role::Error, (10, 200, 190)),
        ] {
            chaotic.set(role, rgb);
        }

        let tuned_score = analyze(&tuned, DARK_BG).score;
        let chaotic_score = analyze(&chaotic, DARK_BG).score;
        assert!(
            tuned_score > chaotic_score + 10,
            "tuned {tuned_score} should clearly beat chaotic {chaotic_score}"
        );
    }

    #[test]
    fn scores_are_stable_and_bounded() {
        let report = analyze(&Palette::default(), DARK_BG);
        assert!(report.score <= 100);
        for criterion in &report.criteria {
            assert!(criterion.score <= 100, "{} out of range", criterion.name);
        }
        // Determinism: the same palette must always score the same.
        assert_eq!(report, analyze(&Palette::default(), DARK_BG));
    }

    #[test]
    fn grade_labels_track_the_score() {
        let mut report = analyze(&Palette::default(), DARK_BG);
        report.score = 95;
        assert_eq!(report.grade(), "excellent");
        report.score = 10;
        assert_eq!(report.grade(), "broken");
    }

    #[test]
    fn light_background_changes_readability_verdicts() {
        let mut palette = Palette::default();
        // Near-white text: great on dark, unreadable on light.
        palette.set(Role::AiText, (250, 250, 250));
        let dark = analyze(&palette, (18, 18, 18));
        let light = analyze(&palette, (255, 255, 255));
        let score_of = |report: &HarmonyReport| {
            report
                .criteria
                .iter()
                .find(|criterion| criterion.name == "readability")
                .expect("readability")
                .score
        };
        assert!(
            score_of(&dark) > score_of(&light),
            "dark {} should beat light {}",
            score_of(&dark),
            score_of(&light)
        );
    }
}

/// Calibration against real, widely-used terminal palettes.
///
/// A harmony score is only useful if it agrees with human judgement. These
/// tests pin that agreement: palettes that thousands of developers chose on
/// purpose (Solarized, Gruvbox, Dracula, Nord) must all score well, and
/// deliberately hostile palettes must score badly. If a scoring tweak inverts
/// any of these, the metric has drifted away from what people actually mean by
/// "harmonious" and the tweak is wrong.
#[cfg(test)]
pub(crate) mod calibration;

#[cfg(test)]
mod score_probe {
    use super::*;
    /// Prints the calibration scores documented in
    /// `docs/TUI_COLOR_CONFIGURATION.md`. Run with `--ignored` when updating
    /// that table so the docs cannot drift from the implementation.
    #[test]
    #[ignore = "reporting helper for the docs table"]
    fn print_documented_scores() {
        for (name, palette) in [
            ("Dracula", super::calibration::dracula()),
            ("Solarized Dark", super::calibration::solarized_dark()),
            ("Nord", super::calibration::nord()),
            ("Gruvbox Dark", super::calibration::gruvbox_dark()),
            ("Neon chaos", super::calibration::neon_chaos()),
            ("Unreadable mud", super::calibration::all_mud()),
        ] {
            println!("| {name} | {} |", analyze(&palette, (18, 18, 18)).score);
        }
    }
}
