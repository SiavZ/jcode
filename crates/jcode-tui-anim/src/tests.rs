// Purpose: Compare optimized donut, gyroscope and ring frames against direct trigonometric reference loops.
// Invariants: Require bitwise equality of the sampled depth and luminance values and identical hit masks.
// Outbound module/file tree:
// crates/jcode-tui-anim/src/tests.rs
// └── crates/jcode-tui-anim/src/lib.rs
use super::*;

// Reference implementations: the EXACT original inline-loop versions, before
// the angle-table optimization. The optimized samplers must reproduce these
// buffers bit-for-bit. Rust never enables fast-math, so replaying the same
// f32 accumulation and the same per-iteration cos()/sin() calls yields
// identical results regardless of opt-level.

fn ref_rotate_xyz(x: f32, y: f32, z: f32, ax: f32, ay: f32, az: f32) -> (f32, f32, f32) {
    let (sx, cx) = ax.sin_cos();
    let (sy, cy) = ay.sin_cos();
    let (sz, cz) = az.sin_cos();
    let y1 = y * cx - z * sx;
    let z1 = y * sx + z * cx;
    let x1 = x * cy + z1 * sy;
    let z2 = -x * sy + z1 * cy;
    let x2 = x1 * cz - y1 * sz;
    let y2 = x1 * sz + y1 * cz;
    (x2, y2, z2)
}

fn ref_donut(
    elapsed: f32,
    sw: usize,
    sh: usize,
    hit: &mut [bool],
    lum_map: &mut [f32],
    z_buf: &mut [f32],
) {
    let a_rot = elapsed * 1.0;
    let b_rot = elapsed * 0.5;
    let cos_a = a_rot.cos();
    let sin_a = a_rot.sin();
    let cos_b = b_rot.cos();
    let sin_b = b_rot.sin();

    let aspect = 0.5;
    let r1 = 1.0f32;
    let r2 = 2.0f32;
    let k2 = 5.0f32;
    let k1 = (sw as f32).min(sh as f32 / aspect) * k2 * 0.35 / (r1 + r2);

    let mut theta: f32 = 0.0;
    while theta < std::f32::consts::TAU {
        let ct = theta.cos();
        let st = theta.sin();

        let mut phi: f32 = 0.0;
        while phi < std::f32::consts::TAU {
            let cp = phi.cos();
            let sp = phi.sin();

            let cx = r2 + r1 * ct;
            let cy = r1 * st;

            let x = cx * (cos_b * cp + sin_a * sin_b * sp) - cy * cos_a * sin_b;
            let y = cx * (sin_b * cp - sin_a * cos_b * sp) + cy * cos_a * cos_b;
            let z = k2 + cos_a * cx * sp + cy * sin_a;
            let ooz = 1.0 / z;

            let xp = (sw as f32 / 2.0 + k1 * ooz * x) as isize;
            let yp = (sh as f32 / 2.0 - k1 * ooz * y * aspect) as isize;

            let lum = cp * ct * sin_b - cos_a * ct * sp - sin_a * st
                + cos_b * (cos_a * st - ct * sin_a * sp);

            if xp >= 0 && (xp as usize) < sw && yp >= 0 && (yp as usize) < sh {
                let idx = yp as usize * sw + xp as usize;
                if ooz > z_buf[idx] {
                    z_buf[idx] = ooz;
                    lum_map[idx] = lum;
                    hit[idx] = true;
                }
            }

            phi += 0.014;
        }
        theta += 0.04;
    }
}

fn ref_gyroscope(
    elapsed: f32,
    sw: usize,
    sh: usize,
    hit: &mut [bool],
    lum_map: &mut [f32],
    z_buf: &mut [f32],
) {
    let rot_x = elapsed * 0.45 + (elapsed * 0.7).sin() * 0.25;
    let rot_y = elapsed * 0.70;
    let rot_z = elapsed * 0.28 + (elapsed * 0.5).cos() * 0.18;
    let cam_dist = 8.5f32;
    let aspect = 0.5;
    let scale_base = (sw as f32).min(sh as f32 / aspect) * 0.20;

    let rings = [(0u8, 2.0f32, 0.17f32), (1, 1.45, 0.15), (2, 0.95, 0.13)];

    for (ring_idx, &(axis, major_r, tube_r)) in rings.iter().enumerate() {
        let phase = elapsed * (0.35 + ring_idx as f32 * 0.15);
        let mut u: f32 = 0.0;
        while u < std::f32::consts::TAU {
            let uu = u + phase;
            let cu = uu.cos();
            let su = uu.sin();

            let mut v: f32 = 0.0;
            while v < std::f32::consts::TAU {
                let cv = v.cos();
                let sv = v.sin();
                let ring_r = major_r + tube_r * cv;

                let (x, y, z, nx, ny, nz) = match axis {
                    0 => {
                        let x = tube_r * sv;
                        let y = ring_r * cu;
                        let z = ring_r * su;
                        (x, y, z, sv, cv * cu, cv * su)
                    }
                    1 => {
                        let x = ring_r * cu;
                        let y = tube_r * sv;
                        let z = ring_r * su;
                        (x, y, z, cv * cu, sv, cv * su)
                    }
                    _ => {
                        let x = ring_r * cu;
                        let y = ring_r * su;
                        let z = tube_r * sv;
                        (x, y, z, cv * cu, cv * su, sv)
                    }
                };

                let (rx, ry, rz) = ref_rotate_xyz(x, y, z, rot_x, rot_y, rot_z);
                let d = cam_dist + rz;
                if d < 0.1 {
                    v += 0.24;
                    continue;
                }

                let proj = cam_dist / d;
                let xp = (sw as f32 / 2.0 + rx * proj * scale_base) as isize;
                let yp = (sh as f32 / 2.0 - ry * proj * scale_base * aspect) as isize;
                let depth = 1.0 / d;

                if xp >= 0 && (xp as usize) < sw && yp >= 0 && (yp as usize) < sh {
                    let idx = yp as usize * sw + xp as usize;
                    if depth > z_buf[idx] {
                        z_buf[idx] = depth;
                        let (rnx, rny, rnz) = ref_rotate_xyz(nx, ny, nz, rot_x, rot_y, rot_z);
                        let lum = (rnx * 0.45 + rny * 0.35 + rnz * 0.20 + 0.20).clamp(-1.0, 1.0);
                        lum_map[idx] = lum;
                        hit[idx] = true;
                    }
                }

                v += 0.24;
            }

            u += 0.035;
        }
    }
}

fn ref_orbit_rings(
    elapsed: f32,
    sw: usize,
    sh: usize,
    hit: &mut [bool],
    lum_map: &mut [f32],
    z_buf: &mut [f32],
) {
    let rot_x = elapsed * 0.32 + (elapsed * 0.45).sin() * 0.30;
    let rot_y = elapsed * 0.56;
    let rot_z = elapsed * 0.22 + (elapsed * 0.38).cos() * 0.22;
    let cam_dist = 8.8f32;
    let aspect = 0.5;
    let scale_base = (sw as f32).min(sh as f32 / aspect) * 0.29;

    let rings = [
        (0u8, 2.35f32, 0.10f32, 0.32f32, 0.0f32),
        (1u8, 1.78f32, 0.11f32, 0.26f32, std::f32::consts::TAU / 3.0),
        (
            2u8,
            1.22f32,
            0.09f32,
            0.20f32,
            2.0 * std::f32::consts::TAU / 3.0,
        ),
        (1u8, 2.70f32, 0.08f32, 0.36f32, std::f32::consts::TAU / 6.0),
    ];

    for (ring_idx, &(axis, major_r, tube_r, orbit_r, phase_offset)) in rings.iter().enumerate() {
        let phase = elapsed * (0.30 + ring_idx as f32 * 0.10) + phase_offset;
        let center_x = orbit_r * phase.cos() * 0.55;
        let center_y = orbit_r * (phase * 0.7).sin() * 0.30;
        let center_z = orbit_r * phase.sin() * 0.50;
        let radius_pulse = 1.0 + 0.08 * (elapsed * 1.1 + phase_offset).sin();

        let mut u: f32 = 0.0;
        while u < std::f32::consts::TAU {
            let uu = u + phase * 0.7;
            let cu = uu.cos();
            let su = uu.sin();

            let mut v: f32 = 0.0;
            while v < std::f32::consts::TAU {
                let cv = v.cos();
                let sv = v.sin();
                let ring_r = major_r * radius_pulse + tube_r * cv;

                let (x, y, z, nx, ny, nz) = match axis {
                    0 => {
                        let x = center_x + tube_r * sv;
                        let y = center_y + ring_r * cu;
                        let z = center_z + ring_r * su;
                        (x, y, z, sv, cv * cu, cv * su)
                    }
                    1 => {
                        let x = center_x + ring_r * cu;
                        let y = center_y + tube_r * sv;
                        let z = center_z + ring_r * su;
                        (x, y, z, cv * cu, sv, cv * su)
                    }
                    _ => {
                        let x = center_x + ring_r * cu;
                        let y = center_y + ring_r * su;
                        let z = center_z + tube_r * sv;
                        (x, y, z, cv * cu, cv * su, sv)
                    }
                };

                let (rx, ry, rz) = ref_rotate_xyz(x, y, z, rot_x, rot_y, rot_z);
                let d = cam_dist + rz;
                if d < 0.1 {
                    v += 0.22;
                    continue;
                }

                let proj = cam_dist / d;
                let xp = (sw as f32 / 2.0 + rx * proj * scale_base) as isize;
                let yp = (sh as f32 / 2.0 - ry * proj * scale_base * aspect) as isize;
                let depth = 1.0 / d;

                if xp >= 0 && (xp as usize) < sw && yp >= 0 && (yp as usize) < sh {
                    let idx = yp as usize * sw + xp as usize;
                    if depth > z_buf[idx] {
                        z_buf[idx] = depth;
                        let (rnx, rny, rnz) = ref_rotate_xyz(nx, ny, nz, rot_x, rot_y, rot_z);
                        let glow = (phase.cos() * 0.10 + ring_idx as f32 * 0.03).clamp(-0.2, 0.2);
                        let lum =
                            (rnx * 0.42 + rny * 0.33 + rnz * 0.25 + 0.18 + glow).clamp(-1.0, 1.0);
                        lum_map[idx] = lum;
                        hit[idx] = true;
                    }
                }

                v += 0.22;
            }

            u += 0.032;
        }
    }
}

type Sampler = fn(f32, usize, usize, &mut [bool], &mut [f32], &mut [f32]);

fn assert_bit_identical(name: &str, reference: Sampler, optimized: Sampler) {
    for &(sw, sh) in &[(120usize, 60usize), (90, 36), (108, 42), (57, 23)] {
        for &elapsed in &[0.0f32, 0.4, 0.8, 1.6, 2.4, 3.3, 5.7, 9.1] {
            let n = sw * sh;
            let (mut h0, mut l0, mut z0) = (vec![false; n], vec![0.0f32; n], vec![0.0f32; n]);
            let (mut h1, mut l1, mut z1) = (vec![false; n], vec![0.0f32; n], vec![0.0f32; n]);
            reference(elapsed, sw, sh, &mut h0, &mut l0, &mut z0);
            optimized(elapsed, sw, sh, &mut h1, &mut l1, &mut z1);

            assert_eq!(h0, h1, "{name}: hit mismatch at {sw}x{sh} t={elapsed}");
            // Compare float buffers by exact bit pattern.
            for i in 0..n {
                assert_eq!(
                    l0[i].to_bits(),
                    l1[i].to_bits(),
                    "{name}: lum[{i}] mismatch at {sw}x{sh} t={elapsed}: {} vs {}",
                    l0[i],
                    l1[i]
                );
                assert_eq!(
                    z0[i].to_bits(),
                    z1[i].to_bits(),
                    "{name}: z[{i}] mismatch at {sw}x{sh} t={elapsed}: {} vs {}",
                    z0[i],
                    z1[i]
                );
            }
        }
    }
}

#[test]
fn donut_table_is_bit_identical_to_reference() {
    assert_bit_identical("donut", ref_donut, sample_donut);
}

#[test]
fn gyroscope_table_is_bit_identical_to_reference() {
    assert_bit_identical("gyroscope", ref_gyroscope, sample_gyroscope);
}

#[test]
fn orbit_rings_table_is_bit_identical_to_reference() {
    assert_bit_identical("orbit_rings", ref_orbit_rings, sample_orbit_rings);
}
