// Purpose: Render a session or swarm replay into deduplicated frames and encode a movie.
// Invariants: Finish frame rendering before encoding and propagate converter and encoder failures.
// Outbound module/file tree:
// crates/jcode-tui/src/video_export.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/swarm_compose.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/video_export/svg.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: ffmpeg [runtime]
// ├── external: ratatui [runtime]
// ├── external: rsvg-convert [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/video_export.rs
// ├── crates/jcode-tui/src/lib.rs
// └── src/cli/tui_launch/replay_command.rs
use anyhow::{Context, Result};
use base64::Engine;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::replay::TimelineEvent;

fn find_command(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    let path_lookup = {
        let exe_name = if name.ends_with(".exe") {
            name.to_string()
        } else {
            format!("{}.exe", name)
        };
        jcode_env::command("where")
            .arg(&exe_name)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(PathBuf::from)
            })
    };

    #[cfg(not(windows))]
    let path_lookup = jcode_env::command("which")
        .arg(name)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()));

    path_lookup.or_else(|| {
        let cargo_bin = jcode_env::home_dir()?.join(".cargo/bin");
        let direct = cargo_bin.join(name);
        if direct.exists() {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            let exe = cargo_bin.join(format!("{}.exe", name));
            if exe.exists() {
                return Some(exe);
            }
        }
        None
    })
}

#[cfg(windows)]
fn get_terminal_font() -> (String, f64) {
    ("JetBrains Mono".to_string(), 11.0)
}

#[cfg(not(windows))]
fn get_terminal_font() -> (String, f64) {
    if let Ok(conf) = std::fs::read_to_string(
        jcode_env::home_dir()
            .unwrap_or_default()
            .join(".config/kitty/kitty.conf"),
    ) {
        let mut family = String::new();
        let mut size: f64 = 11.0;
        for line in conf.lines() {
            let line = line.trim();
            if line.starts_with("font_family ") {
                family = line
                    .strip_prefix("font_family ")
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
            if line.starts_with("font_size ")
                && let Ok(s) = line.strip_prefix("font_size ").unwrap_or("").trim().parse()
            {
                size = s;
            }
        }
        if !family.is_empty() {
            return (family, size);
        }
    }
    ("JetBrains Mono".to_string(), 11.0)
}

fn swarm_export_grid(pane_count: u16) -> (u16, u16) {
    let cols = match pane_count {
        0 | 1 => 1,
        2 => 2,
        4 => 4,
        _ => 2,
    };
    let rows = pane_count.div_ceil(cols).max(1);
    (cols, rows)
}

fn swarm_export_font_size(base_font_size: f64, pane_count: u16, cols: u16, rows: u16) -> f64 {
    if pane_count == 4 && cols == 4 && rows == 1 {
        (base_font_size * 0.8).max(8.0)
    } else {
        base_font_size
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Video export entrypoint mirrors CLI/render configuration knobs"
)]
pub async fn export_video(
    session: &crate::session::Session,
    timeline: &[TimelineEvent],
    speed: f64,
    output_path: &Path,
    width: u16,
    height: u16,
    fps: u32,
    centered_override: Option<bool>,
) -> Result<()> {
    crate::tui::mermaid::set_video_export_mode(true);
    let mut app = crate::tui::App::new_for_replay(session.clone());
    if let Some(centered) = centered_override {
        app.set_centered(centered);
    }

    let (font_family, font_size) = get_terminal_font();
    eprintln!(
        "  Rendering at {}x{}, {}fps, {:.1}x speed (font: {} {}pt)...",
        width, height, fps, speed, font_family, font_size
    );

    let frames = app
        .run_headless_replay(timeline, speed, width, height, fps)
        .await?;

    crate::tui::mermaid::set_video_export_mode(false);

    let font_px = font_size * 96.0 / 72.0;
    let cell_w = (font_px * 0.6).ceil() as u32;
    let cell_h = (font_px * 1.2).ceil() as u32;

    render_svg_pipeline(
        &frames,
        output_path,
        width,
        height,
        fps,
        &font_family,
        font_size,
        cell_w,
        cell_h,
    )
    .await
}

pub async fn export_swarm_video(
    panes: &[crate::replay::PaneReplayInput],
    speed: f64,
    output_path: &Path,
    width: u16,
    height: u16,
    fps: u32,
    centered_override: Option<bool>,
) -> Result<()> {
    if panes.is_empty() {
        anyhow::bail!("No swarm replay panes to export");
    }

    crate::tui::mermaid::set_video_export_mode(true);

    let pane_count = panes.len() as u16;
    let (cols, rows) = swarm_export_grid(pane_count);
    let (font_family, base_font_size) = get_terminal_font();
    let font_size = swarm_export_font_size(base_font_size, pane_count, cols, rows);
    eprintln!(
        "  Rendering swarm replay at {}x{}, {}fps, {:.1}x speed ({} panes, layout: {}x{}, font: {} {:.1}pt)...",
        width,
        height,
        fps,
        speed,
        panes.len(),
        cols,
        rows,
        font_family,
        font_size
    );

    let rows = pane_count.div_ceil(cols).max(1);
    let pane_width = (width / cols).max(1);
    let pane_height = (height / rows).max(1);

    let mut rendered_panes = Vec::with_capacity(panes.len());
    for pane in panes {
        let mut app = crate::tui::App::new_for_replay(pane.session.clone());
        if let Some(centered) = centered_override {
            app.set_centered(centered);
        }
        let frames = app
            .run_headless_replay(&pane.timeline, speed, pane_width, pane_height, fps)
            .await?;
        rendered_panes.push(crate::swarm_compose::SwarmPaneFrames {
            session_id: pane.session.id.clone(),
            title: pane
                .session
                .short_name
                .clone()
                .unwrap_or_else(|| pane.session.id.clone()),
            frames,
        });
    }

    let frames =
        crate::swarm_compose::compose_swarm_buffers(&rendered_panes, width, height, fps, cols);
    crate::tui::mermaid::set_video_export_mode(false);

    let font_px = font_size * 96.0 / 72.0;
    let cell_w = (font_px * 0.6).ceil() as u32;
    let cell_h = (font_px * 1.2).ceil() as u32;

    render_svg_pipeline(
        &frames,
        output_path,
        width,
        height,
        fps,
        &font_family,
        font_size,
        cell_w,
        cell_h,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "SVG pipeline needs explicit frame/render parameters to avoid hidden globals"
)]
async fn render_svg_pipeline(
    frames: &[(f64, Buffer)],
    output_path: &Path,
    width: u16,
    height: u16,
    fps: u32,
    font_family: &str,
    font_size: f64,
    cell_w: u32,
    cell_h: u32,
) -> Result<()> {
    let rsvg = find_command("rsvg-convert").context("rsvg-convert not found")?;
    let ffmpeg = find_command("ffmpeg").context("ffmpeg not found")?;

    let img_w = cell_w * width as u32;
    let img_h = cell_h * height as u32;

    let tmp_dir = std::env::temp_dir().join(format!("jcode_video_{}", std::process::id()));
    if tmp_dir.exists() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
    std::fs::create_dir_all(&tmp_dir)?;

    // Deduplicate frames: hash each buffer and only render unique ones
    let mut unique_by_hash: HashMap<u64, usize> = HashMap::new();
    let mut unique_frames: Vec<(usize, &Buffer)> = Vec::new();
    let mut frame_indices: Vec<usize> = Vec::new();

    for (_t, buf) in frames {
        let h = hash_buffer(buf);
        let idx = *unique_by_hash.entry(h).or_insert_with(|| {
            let idx = unique_frames.len();
            unique_frames.push((idx, buf));
            idx
        });
        frame_indices.push(idx);
    }

    eprintln!(
        "  Rendering {} unique frames as SVG → PNG ({} total)...",
        unique_frames.len(),
        frames.len()
    );

    // Render unique SVGs and convert to PNG in parallel
    let png_dir = tmp_dir.join("png");
    std::fs::create_dir_all(&png_dir)?;

    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let total_unique = unique_frames.len();
    let rendered = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

    for chunk_start in (0..unique_frames.len()).step_by(concurrency) {
        let chunk_end = (chunk_start + concurrency).min(unique_frames.len());
        let mut handles = Vec::new();
        for (i, (_, buf)) in unique_frames
            .iter()
            .enumerate()
            .take(chunk_end)
            .skip(chunk_start)
        {
            let svg = buffer_to_svg(buf, font_family, font_size, cell_w, cell_h);
            let png_path = png_dir.join(format!("unique_{:06}.png", i));
            let rsvg = rsvg.clone();
            handles.push(tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let mut child = jcode_env::tokio_command(&rsvg)
                    .arg("--width")
                    .arg(img_w.to_string())
                    .arg("--height")
                    .arg(img_h.to_string())
                    .arg("--output")
                    .arg(&png_path)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()?;
                if let Some(mut stdin) = child.stdin.take() {
                    stdin.write_all(svg.as_bytes()).await?;
                    drop(stdin);
                }
                child.wait().await
            }));
        }
        for handle in handles {
            let status = handle.await?.context("Failed to run rsvg-convert")?;
            if !status.success() {
                anyhow::bail!("rsvg-convert failed");
            }
            let done = rendered.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if done.is_multiple_of(20) || done == total_unique {
                eprint!("\r  Rendering SVG... {}/{}", done, total_unique);
            }
        }
    }
    eprintln!();

    // Create symlinks for the full frame sequence (ffmpeg needs sequential numbering)
    let seq_dir = tmp_dir.join("seq");
    std::fs::create_dir_all(&seq_dir)?;

    for (frame_num, &unique_idx) in frame_indices.iter().enumerate() {
        let src = png_dir.join(format!("unique_{:06}.png", unique_idx));
        let dst = seq_dir.join(format!("frame_{:06}.png", frame_num));
        crate::platform::symlink_or_copy(&src, &dst)?;
    }

    eprintln!("  Encoding video with ffmpeg...");
    let status = jcode_env::tokio_command(&ffmpeg)
        .arg("-y")
        .arg("-framerate")
        .arg(fps.to_string())
        .arg("-i")
        .arg(seq_dir.join("frame_%06d.png"))
        .arg("-c:v")
        .arg("libx264")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-crf")
        .arg("18")
        .arg("-preset")
        .arg("fast")
        .arg("-tune")
        .arg("animation")
        .arg("-r")
        .arg(fps.to_string())
        .arg("-movflags")
        .arg("faststart")
        .arg("-vf")
        .arg("scale=trunc(iw/2)*2:trunc(ih/2)*2")
        .arg(output_path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .context("Failed to run ffmpeg")?;

    if !status.success() {
        anyhow::bail!("ffmpeg encoding failed");
    }

    eprintln!("  Output: {}", output_path.display());
    if output_path.exists() {
        let size = std::fs::metadata(output_path)?.len();
        eprintln!("  Size: {:.1} MB", size as f64 / 1_048_576.0);
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
}

mod svg;
use svg::buffer_to_svg;

fn hash_buffer(buf: &Buffer) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    buf.area.hash(&mut hasher);
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            cell.symbol().hash(&mut hasher);
            std::mem::discriminant(&cell.fg).hash(&mut hasher);
            match cell.fg {
                Color::Rgb(r, g, b) => {
                    r.hash(&mut hasher);
                    g.hash(&mut hasher);
                    b.hash(&mut hasher);
                }
                Color::Indexed(i) => i.hash(&mut hasher),
                _ => {}
            }
            std::mem::discriminant(&cell.bg).hash(&mut hasher);
            match cell.bg {
                Color::Rgb(r, g, b) => {
                    r.hash(&mut hasher);
                    g.hash(&mut hasher);
                    b.hash(&mut hasher);
                }
                Color::Indexed(i) => i.hash(&mut hasher),
                _ => {}
            }
            cell.modifier.bits().hash(&mut hasher);
        }
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::{swarm_export_font_size, swarm_export_grid};

    #[test]
    fn four_pane_swarm_export_prefers_single_row() {
        assert_eq!(swarm_export_grid(1), (1, 1));
        assert_eq!(swarm_export_grid(2), (2, 1));
        assert_eq!(swarm_export_grid(4), (4, 1));
        assert_eq!(swarm_export_grid(5), (2, 3));
    }

    #[test]
    fn four_wide_swarm_export_uses_smaller_font() {
        assert!((swarm_export_font_size(11.0, 4, 4, 1) - 8.8).abs() < f64::EPSILON);
        assert!((swarm_export_font_size(11.0, 4, 2, 2) - 11.0).abs() < f64::EPSILON);
        assert!((swarm_export_font_size(9.0, 4, 4, 1) - 8.0).abs() < f64::EPSILON);
    }
}
