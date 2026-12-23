// Purpose: Check variant choice, area packing, direct cell drawing and border clipping of the idle animations.
// Invariants: Every variant stays off the viewport border, also in small viewports.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_animations/tests.rs
// ├── crates/jcode-tui-anim/src/glyph.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// └── external: ratatui [test]
use super::*;
use ratatui::widgets::{Paragraph, Widget};

type IdleSampler = fn(f32, usize, usize, &mut [bool], &mut [f32], &mut [f32]);

/// The original Paragraph-based renderer, kept here verbatim so we can prove
/// the in-place `blit_idle` produces a byte-identical `Buffer`.
fn render_idle_via_paragraph(
    buf: &mut Buffer,
    area: Rect,
    hit: &[bool],
    lum_map: &[f32],
    sw: usize,
    time_hue: f32,
    centered: bool,
) {
    const SUB_X: usize = 3;
    const SUB_Y: usize = 3;
    let cw = area.width as usize;
    let ch = area.height as usize;
    let align = if centered {
        Alignment::Center
    } else {
        Alignment::Left
    };

    let lines: Vec<Line<'static>> = (0..ch)
        .map(|row| {
            let spans: Vec<Span<'static>> = (0..cw)
                .map(|col| {
                    let mut pattern = 0u16;
                    let mut total_lum = 0.0f32;
                    let mut hit_count = 0u32;

                    for sy in 0..SUB_Y {
                        for sx in 0..SUB_X {
                            let px = col * SUB_X + sx;
                            let py = row * SUB_Y + sy;
                            let idx = py * sw + px;
                            if hit[idx] {
                                pattern |= 1 << (sy * SUB_X + sx);
                                total_lum += lum_map[idx];
                                hit_count += 1;
                            }
                        }
                    }

                    if hit_count == 0 {
                        Span::raw(" ")
                    } else {
                        let avg_lum = total_lum / hit_count as f32;
                        let coverage = hit_count as f32 / (SUB_X * SUB_Y) as f32;
                        let t = (avg_lum + 1.0) * 0.5;
                        let glyph = shape_char_3x3(pattern, t);

                        let hue = (time_hue + t * 160.0) % 360.0;
                        let hue = if hue < 0.0 { hue + 360.0 } else { hue };

                        let sat = 0.5 + t * 0.4;
                        let val = (0.10 + t * t * 0.90) * (0.55 + coverage * 0.45);
                        let (r, g, b) = hsv_to_rgb(hue, sat, val);
                        Span::styled(String::from(glyph), Style::default().fg(rgb(r, g, b)))
                    }
                })
                .collect();
            Line::from(spans).alignment(align)
        })
        .collect();

    Paragraph::new(lines).render(area, buf);
}

/// The direct-buffer renderer must produce a Buffer byte-identical to the
/// old Paragraph path, for both Center and Left "alignment" (the idle lines
/// are full width, so the offset is always 0), across several sizes/times
/// and all idle variants.
#[test]
fn direct_blit_matches_paragraph() {
    type Sampler = fn(f32, usize, usize, &mut [bool], &mut [f32], &mut [f32]);
    let samplers: &[(&str, Sampler)] = &[
        ("donut", sample_donut),
        ("orbit_rings", sample_orbit_rings),
        ("gyroscope", sample_gyroscope),
        ("black_hole", sample_black_hole),
    ];

    for &(cw, chh) in &[(40u16, 16u16), (80, 30), (120, 40), (57, 23)] {
        const SUB_X: usize = 3;
        const SUB_Y: usize = 3;
        let sw = cw as usize * SUB_X;
        let sh = chh as usize * SUB_Y;
        let area = Rect::new(2, 1, cw, chh);
        let buf_area = Rect::new(0, 0, cw + 4, chh + 2);

        for &(name, sampler) in samplers {
            for &elapsed in &[0.0f32, 0.4, 1.6, 3.3, 7.1] {
                let n = sw * sh;
                let (mut hit, mut lum, mut z) = (vec![false; n], vec![0.0f32; n], vec![0.0f32; n]);
                sampler(elapsed, sw, sh, &mut hit, &mut lum, &mut z);
                let time_hue = elapsed * 40.0;

                for &centered in &[false, true] {
                    let mut buf_ref = Buffer::empty(buf_area);
                    let mut buf_new = Buffer::empty(buf_area);
                    render_idle_via_paragraph(
                        &mut buf_ref,
                        area,
                        &hit,
                        &lum,
                        sw,
                        time_hue,
                        centered,
                    );
                    blit_idle(&mut buf_new, area, &hit, &lum, sw, time_hue);

                    assert_eq!(
                        buf_ref, buf_new,
                        "{name}: buffer mismatch at {cw}x{chh} t={elapsed} centered={centered}"
                    );
                }
            }
        }
    }
}

fn hit_bounds(hit: &[bool], sw: usize, sh: usize) -> Option<(usize, usize, usize, usize)> {
    let mut min_x = sw;
    let mut max_x = 0usize;
    let mut min_y = sh;
    let mut max_y = 0usize;
    let mut any = false;

    for y in 0..sh {
        for x in 0..sw {
            if hit[y * sw + x] {
                any = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }

    any.then_some((min_x, max_x, min_y, max_y))
}

fn assert_idle_sampler_avoids_heavy_border_clipping(name: &str, sampler: IdleSampler) {
    let sw = 120;
    let sh = 60;

    for &elapsed in &[0.0f32, 0.8, 1.6, 2.4] {
        let mut hit = vec![false; sw * sh];
        let mut lum_map = vec![0.0; sw * sh];
        let mut z_buf = vec![0.0; sw * sh];
        sampler(elapsed, sw, sh, &mut hit, &mut lum_map, &mut z_buf);

        let (_min_x, _max_x, _min_y, _max_y) =
            hit_bounds(&hit, sw, sh).unwrap_or_else(|| panic!("{name} should draw pixels"));
        let lit_pixels = hit.iter().filter(|&&value| value).count();
        let border_pixels = hit
            .iter()
            .enumerate()
            .filter(|(idx, value)| {
                if !**value {
                    return false;
                }
                let x = idx % sw;
                let y = idx / sw;
                x == 0 || x + 1 == sw || y == 0 || y + 1 == sh
            })
            .count();

        assert!(
            border_pixels * 12 < lit_pixels.max(1),
            "{name} at t={elapsed} is too clipped at viewport border: border_pixels={border_pixels}, lit_pixels={lit_pixels}"
        );
    }
}

fn assert_idle_sampler_stays_off_border_on_small_viewports(name: &str, sampler: IdleSampler) {
    let sizes = [(90usize, 36usize), (108, 42), (120, 48)];

    for &(sw, sh) in &sizes {
        for &elapsed in &[0.0f32, 0.8, 1.6, 2.4] {
            let mut hit = vec![false; sw * sh];
            let mut lum_map = vec![0.0; sw * sh];
            let mut z_buf = vec![0.0; sw * sh];
            sampler(elapsed, sw, sh, &mut hit, &mut lum_map, &mut z_buf);

            let (min_x, max_x, min_y, max_y) =
                hit_bounds(&hit, sw, sh).unwrap_or_else(|| panic!("{name} should draw pixels"));

            assert!(
                min_x > 0 && max_x + 1 < sw && min_y > 0 && max_y + 1 < sh,
                "{name} at t={elapsed} touches border on small viewport {sw}x{sh}: bounds=({min_x}..={max_x}, {min_y}..={max_y})"
            );
        }
    }
}

#[test]
fn idle_variants_exclude_retired_variants() {
    assert!(!IDLE_VARIANTS.contains(&"knot"));
    assert!(!IDLE_VARIANTS.contains(&"black_hole"));
}

/// The published animation rectangle is packed into a single atomic word so
/// the render path can publish it without a lock. `None` uses an all-ones
/// sentinel, which no real `Rect` can produce because a full-`u16` Rect is
/// not a valid terminal area. Verify the encoding is lossless.
#[test]
fn animation_area_packing_round_trips() {
    for area in [
        Rect::new(0, 0, 0, 0),
        Rect::new(0, 0, 4, 2),
        Rect::new(7, 26, 94, 14),
        Rect::new(u16::MAX - 1, u16::MAX - 1, 1, 1),
        Rect::new(1, 1, u16::MAX, u16::MAX),
    ] {
        let packed = pack_area(Some(area));
        assert_ne!(packed, u64::MAX, "{area:?} collided with the None sentinel");
        assert_eq!(
            unpack_area(packed),
            Some(area),
            "lossy packing for {area:?}"
        );
    }

    assert_eq!(pack_area(None), u64::MAX);
    assert_eq!(unpack_area(pack_area(None)), None);
}

#[test]
fn idle_variants_keep_normal_donut_and_exclude_cube() {
    assert!(IDLE_VARIANTS.contains(&"donut"));
    assert!(!IDLE_VARIANTS.contains(&"pulse_donut"));
    assert!(IDLE_VARIANTS.contains(&"orbit_rings"));
    assert!(!IDLE_VARIANTS.contains(&"three_rings"));
    assert!(!IDLE_VARIANTS.contains(&"cube"));
}

#[test]
fn disabling_three_rings_also_disables_gyroscope_alias() {
    let disabled = expand_disabled_animation_names(["three_rings"]);
    assert!(disabled.contains("three_rings"));
    assert!(disabled.contains("gyroscope"));
}

#[test]
fn variant_selection_avoids_disabled_entries_when_possible() {
    let disabled = expand_disabled_animation_names(["donut", "three_rings"]);
    let variant = choose_animation_variant_from_disabled(IDLE_VARIANTS, 7, &disabled);
    assert_ne!(variant, "donut");
    assert_ne!(variant, "three_rings");
}

#[test]
fn idle_animation_samplers_avoid_heavy_border_clipping() {
    assert_idle_sampler_avoids_heavy_border_clipping("donut", sample_donut);
    assert_idle_sampler_avoids_heavy_border_clipping("three_rings", sample_gyroscope);
    assert_idle_sampler_avoids_heavy_border_clipping("orbit_rings", sample_orbit_rings);
}

#[test]
fn three_rings_fit_small_viewports_without_touching_border() {
    assert_idle_sampler_stays_off_border_on_small_viewports("three_rings", sample_gyroscope);
}
