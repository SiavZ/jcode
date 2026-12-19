// Purpose: Score readability, distinguishing role pairs, hue schemes, chroma and color vision safety.
// Invariants: Use shared role-pair targets and report concrete offending colors while bounding criterion scores.
// Outbound module/file tree:
// crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony/oklab.rs
// └── crates/jcode-tui-style/src/palette.rs
// Inbound consuming file tree:
// crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/harmony/generate.rs
// ├── crates/jcode-tui-style/src/harmony/generate/generation.rs
// └── crates/jcode-tui-style/src/harmony/measured.rs
use super::oklab::{Oklab, simulate_cvd};
use crate::palette::{ALL_ROLES, Palette, Role, to_hex};

/// One scored criterion with human-readable findings.
#[derive(Debug, Clone, PartialEq)]
pub struct Criterion {
    pub name: &'static str,
    /// 0-100, higher is better.
    pub score: u8,
    /// Relative weight in the overall score.
    pub weight: f32,
    /// Specific problems found, best-first. Empty means nothing to fix.
    pub findings: Vec<String>,
    /// Whether this criterion is a hard usability requirement rather than a
    /// matter of taste. Only critical criteria can single-handedly drag the
    /// overall score down: unreadable text is a defect, while an unusual hue
    /// scheme is a legitimate style choice (Solarized breaks textbook hue
    /// rules on purpose and is still widely loved).
    pub critical: bool,
}

/// Role pairs that a user must be able to distinguish instantly. Confusing
/// any of these actively misleads (e.g. mistaking an error for a success).
pub(crate) const MUST_DISTINGUISH: &[(Role, Role)] = &[
    (Role::Success, Role::Error),
    (Role::Success, Role::Warning),
    (Role::Warning, Role::Error),
    (Role::User, Role::Ai),
    (Role::Accent, Role::System),
    (Role::Info, Role::Success),
    (Role::Queued, Role::Asap),
    // Both are status indicators shown in the same column, so a collision here
    // makes the status unreadable. Visual inspection of generated palettes
    // caught them landing on the same hue, which no test had covered.
    (Role::System, Role::Queued),
];
// `user`/`info` and `ai`/`accent` are deliberately *not* listed: Dracula and
// other loved palettes make those similar on purpose, and they never appear in
// the same column, so requiring separation would flag good palettes.

// Note on omissions: `dim`/`tool` are intentionally *both* low-emphasis grays
// in nearly every real palette (Solarized, Nord), so demanding they differ
// would penalize good palettes for doing the right thing.

/// Minimum acceptable oklab distance for a must-distinguish pair.
pub(crate) const DISTINCT_TARGET: f32 = 0.20;

/// Minimum acceptable lightness contrast for body text against the terminal
/// background, in oklab lightness units. ~0.40 corresponds to comfortably
/// readable text; below ~0.25 is a strain.
pub(crate) const CONTRAST_TARGET: f32 = 0.40;

fn ratio_score(actual: f32, target: f32) -> f32 {
    (actual / target).clamp(0.0, 1.0)
}

pub(super) fn as_percent(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Combine per-item sub-scores into a criterion score.
///
/// A plain mean lets a single unreadable role or a single colliding pair hide
/// behind twenty fine ones, which is exactly the failure a user cares about.
/// Weighting the worst item heavily keeps "one thing is badly broken" visible
/// in the score while still rewarding overall quality.
fn aggregate(scores: &[f32]) -> f32 {
    if scores.is_empty() {
        return 1.0;
    }
    let mean = scores.iter().sum::<f32>() / scores.len() as f32;
    let worst = scores.iter().copied().fold(f32::MAX, f32::min);
    0.4 * mean + 0.6 * worst
}

pub(super) fn readability(palette: &Palette, background: (u8, u8, u8)) -> Criterion {
    let bg = Oklab::from_rgb(background);
    let mut findings = Vec::new();
    let mut worst_scores = Vec::new();

    for role in ALL_ROLES.iter().copied() {
        if role.is_background() {
            // Backgrounds are judged by how little they fight the terminal
            // background, not by contrast against it.
            let distance = Oklab::from_rgb(palette.rgb(role)).distance(bg);
            if distance > 0.45 {
                findings.push(format!(
                    "{} ({}) is a jarringly strong background; keep panel backgrounds close to the terminal background",
                    role.key(),
                    to_hex(palette.rgb(role))
                ));
                worst_scores.push(0.5);
            } else {
                worst_scores.push(1.0);
            }
            continue;
        }

        let contrast = (Oklab::from_rgb(palette.rgb(role)).l - bg.l).abs();
        // `dim` and `pending` are intentionally low-contrast, so hold them to a
        // reduced target instead of flagging them by design.
        let target = if matches!(role, Role::Dim | Role::Pending | Role::Border) {
            CONTRAST_TARGET * 0.55
        } else {
            CONTRAST_TARGET
        };
        let score = ratio_score(contrast, target);
        if score < 0.85 {
            findings.push(format!(
                "{} ({}) has low contrast against the background (lightness delta {:.2}, want {:.2})",
                role.key(),
                to_hex(palette.rgb(role)),
                contrast,
                target
            ));
        }
        worst_scores.push(score);
    }

    let mean = aggregate(&worst_scores);
    findings.sort();
    Criterion {
        name: "readability",
        score: as_percent(mean),
        weight: 3.0,
        findings,
        critical: true,
    }
}

pub(super) fn distinctness(palette: &Palette) -> Criterion {
    let mut findings = Vec::new();
    let mut scores = Vec::new();
    for (left, right) in MUST_DISTINGUISH.iter().copied() {
        let distance =
            Oklab::from_rgb(palette.rgb(left)).distance(Oklab::from_rgb(palette.rgb(right)));
        let score = ratio_score(distance, DISTINCT_TARGET);
        if score < 0.85 {
            findings.push(format!(
                "{} ({}) and {} ({}) look too similar (distance {:.2}, want {:.2})",
                left.key(),
                to_hex(palette.rgb(left)),
                right.key(),
                to_hex(palette.rgb(right)),
                distance,
                DISTINCT_TARGET
            ));
        }
        scores.push(score);
    }
    let mean = aggregate(&scores);
    Criterion {
        name: "distinctness",
        score: as_percent(mean),
        weight: 2.0,
        findings,
        critical: true,
    }
}

/// Recognized hue relationships, as offsets from a base hue.
const SCHEMES: &[(&str, &[f32])] = &[
    ("monochromatic", &[0.0]),
    ("analogous", &[0.0, 30.0, -30.0, 60.0, -60.0]),
    ("complementary", &[0.0, 180.0]),
    ("split-complementary", &[0.0, 150.0, 210.0]),
    ("triadic", &[0.0, 120.0, 240.0]),
    ("tetradic", &[0.0, 90.0, 180.0, 270.0]),
];

pub(crate) fn hue_delta(a: f32, b: f32) -> f32 {
    let diff = (a - b).abs() % 360.0;
    diff.min(360.0 - diff)
}

pub(super) fn hue_harmony(palette: &Palette) -> (Criterion, &'static str) {
    // Only chromatic roles carry hue information; neutrals (grays, near-white
    // text) belong to every scheme and would wash out the measurement.
    let hues: Vec<(Role, f32)> = ALL_ROLES
        .iter()
        .copied()
        .filter_map(|role| {
            let lab = Oklab::from_rgb(palette.rgb(role));
            (lab.chroma() >= 0.04).then_some((role, lab.hue_degrees()))
        })
        .collect();

    if hues.len() < 2 {
        return (
            Criterion {
                name: "hue harmony",
                score: 100,
                weight: 2.0,
                findings: Vec::new(),
                critical: false,
            },
            "monochromatic",
        );
    }

    // Try every scheme anchored on every present hue, and keep the best fit.
    /// Best scheme fit so far: mean hue deviation, scheme name, and each
    /// chromatic role's deviation from its nearest scheme target.
    struct Fit {
        mean_deviation: f32,
        scheme: &'static str,
        deviations: Vec<(Role, f32)>,
    }

    let mut best: Option<Fit> = None;
    for (name, offsets) in SCHEMES.iter().copied() {
        for (_, anchor) in hues.iter().copied() {
            let targets: Vec<f32> = offsets
                .iter()
                .map(|offset| (anchor + offset).rem_euclid(360.0))
                .collect();
            let mut deviations = Vec::new();
            for (role, hue) in hues.iter().copied() {
                let nearest = targets
                    .iter()
                    .map(|target| hue_delta(hue, *target))
                    .fold(f32::MAX, f32::min);
                deviations.push((role, nearest));
            }
            let mean = deviations
                .iter()
                .map(|(_, deviation)| *deviation)
                .sum::<f32>()
                / deviations.len() as f32;
            if best
                .as_ref()
                .is_none_or(|previous| mean < previous.mean_deviation)
            {
                best = Some(Fit {
                    mean_deviation: mean,
                    scheme: name,
                    deviations,
                });
            }
        }
    }

    // `SCHEMES` is non-empty so a fit is always found, but express that as a
    // fallback rather than an assertion: this runs while rendering a user's
    // palette, and no scoring detail is worth risking a panic there. A missing
    // fit degrades to "no hue structure detected".
    let Some(Fit {
        mean_deviation,
        scheme,
        deviations,
    }) = best
    else {
        return (
            Criterion {
                name: "hue harmony",
                score: 100,
                weight: 2.0,
                findings: Vec::new(),
                critical: false,
            },
            "unknown",
        );
    };
    // A 45 degree mean deviation is where hues stop reading as related at all;
    // real palettes routinely sit 15-25 degrees off a textbook scheme.
    let score = 1.0 - (mean_deviation / 45.0).clamp(0.0, 1.0);
    let mut outliers: Vec<(Role, f32)> = deviations
        .into_iter()
        .filter(|(_, deviation)| *deviation > 35.0)
        .collect();
    outliers.sort_by(|left, right| right.1.total_cmp(&left.1));
    let findings = outliers
        .into_iter()
        .map(|(role, deviation)| {
            format!(
                "{} ({}) sits {deviation:.0}° off the palette's {scheme} hue structure",
                role.key(),
                to_hex(palette.rgb(role))
            )
        })
        .collect();

    (
        Criterion {
            name: "hue harmony",
            score: as_percent(score),
            weight: 1.5,
            findings,
            critical: false,
        },
        scheme,
    )
}

pub(super) fn chroma_coherence(palette: &Palette) -> Criterion {
    // Grade the palette's *accent* colors. Text and background roles are
    // near-neutral by design, and including them would dilute an oversaturated
    // accent set behind a wall of grays.
    let chromas: Vec<(Role, f32)> = ALL_ROLES
        .iter()
        .copied()
        .filter(|role| !role.is_background())
        .map(|role| (role, Oklab::from_rgb(palette.rgb(role)).chroma()))
        .filter(|(_, chroma)| *chroma >= 0.04)
        .collect();
    if chromas.len() < 2 {
        return Criterion {
            name: "chroma coherence",
            score: 100,
            weight: 1.5,
            findings: Vec::new(),
            critical: false,
        };
    }

    let mean = chromas.iter().map(|(_, c)| *c).sum::<f32>() / chromas.len() as f32;
    let variance = chromas
        .iter()
        .map(|(_, c)| (c - mean) * (c - mean))
        .sum::<f32>()
        / chromas.len() as f32;
    let deviation = variance.sqrt();
    // Judge the spread *relative* to the palette's own saturation level: a
    // vivid palette is allowed vivid variation, while a pastel palette should
    // stay pastel. An absolute threshold mislabeled saturated-but-coherent
    // palettes (Gruvbox, Dracula) as incoherent.
    let relative = if mean > 0.0 { deviation / mean } else { 0.0 };
    let spread_score = 1.0 - (relative / 1.4).clamp(0.0, 1.0);

    // Intensity matters as much as consistency. Terminal palettes live in a
    // comfortable chroma band: below it everything is washed-out gray, above it
    // (fully saturated neon) long reading sessions are fatiguing and the colors
    // stop reading as a designed set. Every palette people actually adopt sits
    // inside this band, so grading it catches "technically distinct but
    // unbearable" palettes that spread alone rates highly.
    // Bounds calibrated against palettes people actually adopt: Nord and
    // Solarized sit near the low end, Dracula and Gruvbox near the high end,
    // and fully saturated sRGB primaries (chroma ~0.25+) fall outside.
    const COMFORTABLE_CHROMA: std::ops::RangeInclusive<f32> = 0.045..=0.20;
    let intensity_of = |chroma: f32| {
        if COMFORTABLE_CHROMA.contains(&chroma) {
            1.0
        } else if chroma < *COMFORTABLE_CHROMA.start() {
            (chroma / COMFORTABLE_CHROMA.start()).clamp(0.0, 1.0)
        } else {
            (1.0 - (chroma - COMFORTABLE_CHROMA.end()) / 0.05).clamp(0.0, 1.0)
        }
    };
    // Score intensity per role, not on the mean: a handful of screaming neon
    // roles must not be averaged away by the well-behaved ones they sit next to.
    let intensities: Vec<f32> = chromas
        .iter()
        .map(|(_, chroma)| intensity_of(*chroma))
        .collect();
    let intensity_score = aggregate(&intensities);
    let score = spread_score.min(intensity_score);

    let mut findings = Vec::new();
    if intensity_score < 0.85 {
        findings.push(if mean >= *COMFORTABLE_CHROMA.end() {
            format!(
                "the palette is oversaturated overall (mean chroma {mean:.2}); fully saturated \
                 colors are fatiguing to read for long stretches"
            )
        } else {
            format!(
                "the palette is washed out overall (mean chroma {mean:.2}); colors barely read as \
                 colors"
            )
        });
    }
    for (role, chroma) in chromas {
        if mean > 0.0 && (chroma - mean).abs() / mean > 1.1 {
            let direction = if chroma > mean {
                "much more saturated"
            } else {
                "much less saturated"
            };
            findings.push(format!(
                "{} ({}) is {direction} than the rest of the palette",
                role.key(),
                to_hex(palette.rgb(role))
            ));
        }
    }

    Criterion {
        name: "chroma coherence",
        score: as_percent(score),
        weight: 1.5,
        findings,
        // Critical: a palette far outside the comfortable saturation band is
        // physically tiring to read for hours, which is a usability defect
        // rather than a style preference.
        critical: true,
    }
}

pub(super) fn colorblind_safety(palette: &Palette) -> Criterion {
    let mut findings = Vec::new();
    let mut scores = Vec::new();
    for (label, deuteranopia) in [("deuteranopia", true), ("protanopia", false)] {
        for (left, right) in MUST_DISTINGUISH.iter().copied() {
            let a = Oklab::from_rgb(simulate_cvd(palette.rgb(left), deuteranopia));
            let b = Oklab::from_rgb(simulate_cvd(palette.rgb(right), deuteranopia));
            let distance = a.distance(b);
            let score = ratio_score(distance, DISTINCT_TARGET);
            if score < 0.7 {
                findings.push(format!(
                    "{} and {} become indistinguishable under {label} (distance {:.2})",
                    left.key(),
                    right.key(),
                    distance
                ));
            }
            scores.push(score);
        }
    }
    let mean = aggregate(&scores);
    findings.sort();
    findings.dedup();
    Criterion {
        name: "colorblind safety",
        score: as_percent(mean),
        // Advisory rather than critical: red/green semantics are a terminal-wide
        // convention that essentially every established palette follows, so
        // treating it as a hard defect would mark all of them broken. The
        // findings still tell a user exactly which pairs to fix.
        weight: 1.0,
        findings,
        critical: false,
    }
}
