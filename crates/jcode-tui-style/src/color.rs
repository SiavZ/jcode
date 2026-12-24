// Purpose: Detect terminal color support, quantize RGB to xterm indices and clear bounded buffer regions.
// Invariants: Respect the glyph safety override and compare cube and grayscale candidates before choosing an index.
// Outbound module/file tree:
// crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-style/src/color/tests.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-permissions/src/render.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// ├── crates/jcode-tui-style/src/color/tests.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/palette/buffer_tests.rs
// ├── crates/jcode-tui-style/src/palette/light_theme_interaction.rs
// ├── crates/jcode-tui-style/src/palette/tests.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui-style/src/theme_mode/tests.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── crates/jcode-tui-workspace/src/workspace_map_widget.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget_timeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_progress.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/overnight.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_batch_children.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_failure_row_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_render_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_row_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_activity.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_card_layout.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_card_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_provider_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_report.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/interaction_links.rs
// ├── crates/jcode-tui/src/tui/ui_tests/palette_topology.rs
// ├── crates/jcode-tui/src/tui/ui_tests/rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/todo_blocker_notes.rs
// ├── crates/jcode-tui/src/tui/ui_todo_changes.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_row.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/blockers.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/phases.rs
// └── crates/jcode-tui/src/tui/ui_tools/usage_header.rs
use ratatui::style::Color;
use std::sync::OnceLock;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorCapability {
    TrueColor,
    Color256,
}

static CAPABILITY: OnceLock<ColorCapability> = OnceLock::new();

/// Test-only override for [`color_capability`]. 0 = none, 1 = truecolor.
///
/// A `OnceLock` first-init pin is not enough here: in a full test run some
/// earlier test has usually already initialized `CAPABILITY` from the host
/// environment, so a later pin would silently no-op. Production code never
/// writes this.
static CAPABILITY_OVERRIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn color_capability() -> ColorCapability {
    if CAPABILITY_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) == 1 {
        return ColorCapability::TrueColor;
    }
    *CAPABILITY.get_or_init(detect_color_capability)
}

/// Pin the process-global color capability to truecolor.
///
/// Tests that assert on rendered RGB values (palette topology, harmony
/// scoring) call this so the frame under test does not depend on the host's
/// `COLORTERM`/`TERM`: a hosted CI runner detects 256-color and quantizes
/// every rendered color, which breaks family matching in
/// `role_for_rendered`. The override stays set for the rest of the process,
/// which is safe for tests (color capability is not what other tests assert)
/// and unreachable in production, where nothing calls this.
pub fn pin_truecolor_for_tests() {
    CAPABILITY_OVERRIDE.store(1, std::sync::atomic::Ordering::Relaxed);
}

/// Terminals whose GPU glyph atlas corrupts under heavy per-cell *truecolor*
/// churn (the macOS 26 "garbled glyphs" bug in the VS Code integrated terminal
/// and Apple Terminal; see `jcode_app_core::perf` and issue #330). These
/// renderers key their rasterized-glyph cache on the full 24-bit color, so the
/// continuous color animations jcode emits (shimmer, rainbow, pulsing tool
/// colors) generate an effectively unbounded set of atlas entries, overflowing
/// it and re-rendering stale cached glyphs as boxes.
///
/// Capping these terminals to the 256-color palette bounds the distinct-color
/// space to a value the atlas can actually cache, which keeps the animations
/// working while eliminating the unbounded churn. Robust GPU terminals
/// (Ghostty / iTerm2 / kitty / WezTerm / Alacritty) are unaffected and keep
/// full truecolor.
///
/// Overridable with `JCODE_GLYPH_SAFE_MODE=on|off` (shared with the perf
/// policy) so users can force or disable the compatibility behavior.
fn fragile_glyph_cache_terminal() -> bool {
    if let Ok(raw) = jcode_env::var("JCODE_GLYPH_SAFE_MODE") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => return true,
            "0" | "false" | "no" | "off" => return false,
            _ => {}
        }
    }

    if !cfg!(target_os = "macos") {
        return false;
    }

    // Mirror of `jcode_app_core::perf::detect_terminal` for the two affected
    // terminals (kept local to avoid a crate dependency from tui-style).
    match jcode_env::var("TERM_PROGRAM") {
        Ok(tp) => {
            let tp = tp.to_ascii_lowercase();
            tp == "vscode" || tp == "apple_terminal"
        }
        Err(_) => false,
    }
}

fn detect_color_capability() -> ColorCapability {
    let raw = detect_raw_color_capability();
    // Downgrade truecolor to 256-color on terminals with a fragile glyph
    // atlas so animated colors quantize to a bounded palette instead of
    // overflowing the atlas (#330).
    if raw == ColorCapability::TrueColor && fragile_glyph_cache_terminal() {
        return ColorCapability::Color256;
    }
    raw
}

fn detect_raw_color_capability() -> ColorCapability {
    if let Ok(val) = jcode_env::var("COLORTERM") {
        let v = val.to_lowercase();
        if v == "truecolor" || v == "24bit" {
            return ColorCapability::TrueColor;
        }
    }

    if let Ok(term_program) = jcode_env::var("TERM_PROGRAM") {
        let tp = term_program.to_lowercase();
        if tp == "ghostty"
            || tp == "iterm.app"
            || tp == "wezterm"
            || tp == "warp"
            || tp == "alacritty"
            || tp == "hyper"
        {
            return ColorCapability::TrueColor;
        }
    }

    if jcode_env::var("GHOSTTY_RESOURCES_DIR").is_ok()
        || jcode_env::var("GHOSTTY_BIN_DIR").is_ok()
        || jcode_env::var("WEZTERM_EXECUTABLE").is_ok()
        || jcode_env::var("WEZTERM_PANE").is_ok()
    {
        return ColorCapability::TrueColor;
    }

    if let Ok(term) = jcode_env::var("TERM") {
        let t = term.to_lowercase();
        if t.contains("kitty") || t.contains("ghostty") || t.contains("alacritty") {
            return ColorCapability::TrueColor;
        }
        if t.contains("256color") {
            return ColorCapability::Color256;
        }
    }

    ColorCapability::Color256
}

pub fn has_truecolor() -> bool {
    color_capability() == ColorCapability::TrueColor
}

pub fn clear_buf(area: Rect, buf: &mut Buffer) {
    for x in area.left()..area.right() {
        for y in area.top()..area.bottom() {
            buf[(x, y)].reset();
        }
    }
}

/// Build a renderable color from an RGB literal, quantizing for 256-color
/// terminals.
///
/// User color configuration is *not* applied here. It is applied once per
/// frame at the buffer level (`theme_mode::adapt_buffer_for_display`) so a color
/// can never be remapped twice. See `palette` for why that choke point is the
/// single place colors are substituted.
#[inline]
pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    if has_truecolor() {
        Color::Rgb(r, g, b)
    } else {
        Color::Indexed(rgb_to_xterm256(r, g, b))
    }
}

// The xterm-256 color cube: indices 16-231 map to a 6x6x6 RGB cube.
// Each axis uses values: 0, 95, 135, 175, 215, 255 (indices 0-5).
// Indices 232-255 are a grayscale ramp from rgb(8,8,8) to rgb(238,238,238).
pub(crate) fn rgb_to_xterm256(r: u8, g: u8, b: u8) -> u8 {
    let gray_avg = (r as u16 + g as u16 + b as u16) / 3;

    let cube_idx = nearest_cube_index(r, g, b);
    let cube_color = cube_index_to_rgb(cube_idx);
    let cube_dist = color_distance(r, g, b, cube_color.0, cube_color.1, cube_color.2);

    // Always evaluate the grayscale ramp candidate too and pick whichever is
    // perceptually closer. The previous `is_grayish` gate (all channels within
    // 15 of each other) excluded near-neutral colors whose channels happened to
    // span exactly 15, so subtle dark gray-blues like the user-prompt
    // background `rgb(35,40,50)` snapped to a saturated navy cube corner
    // (index 17 = `(0,0,95)`) on 256-color terminals such as Apple Terminal.
    // Comparing both candidates is strictly never worse and keeps these tones
    // reading as the intended neutral gray.
    let gray_idx = nearest_gray_index(gray_avg as u8);
    let gray_val = gray_index_to_value(gray_idx);
    let gray_dist = color_distance(r, g, b, gray_val, gray_val, gray_val);

    if gray_dist < cube_dist {
        return 232 + gray_idx;
    }

    cube_idx as u8 + 16
}

const CUBE_VALUES: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Return the one or two cube axis indices whose value is nearest `v`. There
/// are exactly two when `v` sits at a midpoint between adjacent steps (e.g.
/// 115 is equidistant from 95 and 135); those are genuine ties that the older
/// code silently resolved toward the lower step.
fn nearest_cube_components(v: u8) -> ([u8; 2], usize) {
    let mut best = 0u8;
    let mut best_dist = u16::MAX;
    for (i, &cv) in CUBE_VALUES.iter().enumerate() {
        let d = (v as i16 - cv as i16).unsigned_abs();
        if d < best_dist {
            best_dist = d;
            best = i as u8;
        }
    }
    // Check whether the next step up ties the best distance.
    let next = best as usize + 1;
    if next < CUBE_VALUES.len() && (v as i16 - CUBE_VALUES[next] as i16).unsigned_abs() == best_dist
    {
        ([best, best + 1], 2)
    } else {
        ([best, best], 1)
    }
}

/// Hue scaled to 0..1530 (= 6 * 255) using only integer math, mirroring HSV
/// hue ordering. Achromatic colors return 0 so a gray candidate never looks
/// "hue-closer" to a tinted target than a same-hue cube color.
fn hue_scaled(r: u8, g: u8, b: u8) -> i32 {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = max - min;
    if chroma == 0 {
        return 0;
    }
    let h = if max == r {
        ((g - b) * 255 / chroma).rem_euclid(1530)
    } else if max == g {
        (b - r) * 255 / chroma + 510
    } else {
        (r - g) * 255 / chroma + 1020
    };
    h.rem_euclid(1530)
}

fn hue_distance(target_hue: i32, r: u8, g: u8, b: u8) -> i32 {
    let d = (target_hue - hue_scaled(r, g, b)).abs();
    d.min(1530 - d)
}

/// Pick the nearest cube color, breaking exact per-channel ties in favor of the
/// candidate whose hue best matches the target (then higher chroma). All tie
/// candidates are equidistant under the weighted metric, so this never picks a
/// color farther from the target; it only stops light tints like
/// `rgb(190,210,235)` from collapsing onto a duller, hue-shifted neighbor
/// (e.g. teal `(175,215,215)` instead of light blue `(175,215,255)`) on
/// 256-color terminals such as Apple Terminal.
fn nearest_cube_index(r: u8, g: u8, b: u8) -> u16 {
    let (rs, rn) = nearest_cube_components(r);
    let (gs, gn) = nearest_cube_components(g);
    let (bs, bn) = nearest_cube_components(b);

    if rn == 1 && gn == 1 && bn == 1 {
        return rs[0] as u16 * 36 + gs[0] as u16 * 6 + bs[0] as u16;
    }

    let target_hue = hue_scaled(r, g, b);
    let mut best_idx = 0u16;
    let mut best_key = (i32::MAX, i32::MIN);
    for &ri in &rs[..rn] {
        for &gi in &gs[..gn] {
            for &bi in &bs[..bn] {
                let cr = CUBE_VALUES[ri as usize];
                let cg = CUBE_VALUES[gi as usize];
                let cb = CUBE_VALUES[bi as usize];
                let chroma = cr.max(cg).max(cb) as i32 - cr.min(cg).min(cb) as i32;
                let key = (hue_distance(target_hue, cr, cg, cb), -chroma);
                if key < best_key {
                    best_key = key;
                    best_idx = ri as u16 * 36 + gi as u16 * 6 + bi as u16;
                }
            }
        }
    }
    best_idx
}

fn cube_index_to_rgb(idx: u16) -> (u8, u8, u8) {
    let bi = (idx % 6) as usize;
    let gi = ((idx / 6) % 6) as usize;
    let ri = (idx / 36) as usize;
    (CUBE_VALUES[ri], CUBE_VALUES[gi], CUBE_VALUES[bi])
}

fn nearest_gray_index(v: u8) -> u8 {
    // Grayscale ramp: 232-255, values 8, 18, 28, ..., 238 (24 steps, step=10).
    // Use signed math so values just below the first ramp entry (1..=7) round
    // to index 0 instead of underflowing (`v - 8`).
    if v > 243 {
        return 23;
    }
    (((v as i16 - 8 + 5) / 10).clamp(0, 23)) as u8
}

fn gray_index_to_value(idx: u8) -> u8 {
    8 + idx * 10
}

fn color_distance(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> u32 {
    let dr = r1 as i32 - r2 as i32;
    let dg = g1 as i32 - g2 as i32;
    let db = b1 as i32 - b2 as i32;
    // Weighted Euclidean - human eye is more sensitive to green
    (2 * dr * dr + 4 * dg * dg + 3 * db * db) as u32
}

pub fn indexed_to_rgb(idx: u8) -> (u8, u8, u8) {
    if idx >= 232 {
        let v = gray_index_to_value(idx - 232);
        (v, v, v)
    } else if idx >= 16 {
        cube_index_to_rgb((idx - 16) as u16)
    } else {
        match idx {
            0 => (0, 0, 0),
            1 => (128, 0, 0),
            2 => (0, 128, 0),
            3 => (128, 128, 0),
            4 => (0, 0, 128),
            5 => (128, 0, 128),
            6 => (0, 128, 128),
            7 => (192, 192, 192),
            8 => (128, 128, 128),
            9 => (255, 0, 0),
            10 => (0, 255, 0),
            11 => (255, 255, 0),
            12 => (0, 0, 255),
            13 => (255, 0, 255),
            14 => (0, 255, 255),
            _ => (255, 255, 255),
        }
    }
}

#[cfg(test)]
mod tests;
