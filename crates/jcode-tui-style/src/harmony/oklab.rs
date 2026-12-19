// Purpose: Convert sRGB to Oklab and back, measure perceptual differences and simulate two color vision deficiencies.
// Invariants: Reduce chroma toward the display gamut before clamping and apply deficiency projections in linear RGB.
// Outbound module/file tree:
// crates/jcode-tui-style/src/harmony/oklab.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-style/src/harmony/oklab.rs
// ├── crates/jcode-tui-style/examples/light_bench.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/harmony/criteria.rs
// ├── crates/jcode-tui-style/src/harmony/generate.rs
// ├── crates/jcode-tui-style/src/harmony/generate/generation.rs
// ├── crates/jcode-tui-style/src/harmony/graph.rs
// ├── crates/jcode-tui-style/src/harmony/measured.rs
// └── crates/jcode-tui-style/src/palette.rs
/// A color in the Oklab perceptual space.
///
/// `l` is perceived lightness in 0..1, `a`/`b` are the green-red and
/// blue-yellow opponent axes (roughly -0.4..0.4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

fn srgb_to_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f32) -> u8 {
    let c = channel.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Oklab {
    /// Convert sRGB to Oklab (Björn Ottosson's transform).
    pub fn from_rgb((r, g, b): (u8, u8, u8)) -> Self {
        let (r, g, b) = (srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
        let l = 0.412_221_47 * r + 0.536_332_5 * g + 0.051_445_995 * b;
        let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
        let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_5 * b;
        let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
        Self {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    /// Convert back to sRGB, reducing chroma until the color fits the gamut.
    ///
    /// Naive per-channel clamping shifts hue and lightness, which is how a
    /// requested "vivid green" silently becomes a different color. Scaling
    /// chroma down instead preserves hue and lightness, which is what the
    /// generator and the literal remapper both rely on.
    pub fn to_rgb(self) -> (u8, u8, u8) {
        let mut candidate = self;
        for _ in 0..24 {
            if candidate.in_gamut() {
                return candidate.to_rgb_clamped();
            }
            candidate.a *= 0.92;
            candidate.b *= 0.92;
        }
        candidate.to_rgb_clamped()
    }

    /// Whether this color survives a round trip to sRGB without clipping.
    fn in_gamut(self) -> bool {
        let (r, g, b) = self.to_linear_rgb();
        (-0.001..=1.001).contains(&r)
            && (-0.001..=1.001).contains(&g)
            && (-0.001..=1.001).contains(&b)
    }

    fn to_linear_rgb(self) -> (f32, f32, f32) {
        let l = self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b;
        let m = self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b;
        let s = self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b;
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        (
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        )
    }

    fn to_rgb_clamped(self) -> (u8, u8, u8) {
        let (r, g, b) = self.to_linear_rgb();
        (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
    }

    /// Perceptual distance (Euclidean in Oklab).
    pub fn distance(self, other: Self) -> f32 {
        let dl = self.l - other.l;
        let da = self.a - other.a;
        let db = self.b - other.b;
        (dl * dl + da * da + db * db).sqrt()
    }

    /// Chroma (colorfulness): distance from the neutral axis.
    pub fn chroma(self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    /// Hue angle in degrees (0..360). Meaningless for near-neutral colors.
    pub fn hue_degrees(self) -> f32 {
        let degrees = self.b.atan2(self.a).to_degrees();
        if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        }
    }
}

/// Simulate common color vision deficiencies with the Brettel-style
/// linear-RGB projections (the standard approximation used by accessibility
/// tooling).
pub(crate) fn simulate_cvd(rgb: (u8, u8, u8), deuteranopia: bool) -> (u8, u8, u8) {
    let (r, g, b) = (
        srgb_to_linear(rgb.0),
        srgb_to_linear(rgb.1),
        srgb_to_linear(rgb.2),
    );
    let (r2, g2, b2) = if deuteranopia {
        (0.625 * r + 0.375 * g, 0.7 * r + 0.3 * g, 0.3 * g + 0.7 * b)
    } else {
        (
            0.567 * r + 0.433 * g,
            0.558 * r + 0.442 * g,
            0.242 * g + 0.758 * b,
        )
    };
    (linear_to_srgb(r2), linear_to_srgb(g2), linear_to_srgb(b2))
}
