// Purpose: Validate formulas, resolve TeX commands and cache rasterized DVI or PDF output.
// Invariants: Bound command duration, disable shell escape and key artifacts by rendering inputs and version.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── external: dvipng [runtime]
// ├── external: image [runtime]
// ├── external: latex [runtime]
// ├── external: pdflatex [runtime]
// ├── external: pdftocairo [runtime]
// ├── external: tempfile [runtime]
// └── external: wait-timeout [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// └── crates/jcode-tui-markdown/src/toolchain_tests.rs
use image::GenericImageView;
use std::fs;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use wait_timeout::ChildExt;

// Bump whenever rendering output changes so stale images are not reused.
const RENDERER_VERSION: u8 = 6;
pub(super) const MAX_SOURCE_BYTES: usize = 32 * 1024;
pub(super) const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const FOREGROUND: (u8, u8, u8) = super::MATH_FOREGROUND;
const FALLBACK_RENDER_DPI: u16 = 240;
const MIN_RENDER_DPI: u16 = 240;
const MAX_RENDER_DPI: u16 = 480;
const DPI_PER_CELL_PIXEL: u16 = 9;
const DPI_QUANTUM: u16 = 12;

/// Count of blocking TeX toolchain invocations. The draw path must never
/// increment this (see #735): only the deferred worker thread may.
#[cfg(test)]
static TEST_TOOLCHAIN_RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub(super) fn test_toolchain_runs() -> u64 {
    TEST_TOOLCHAIN_RUNS.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub(super) struct Toolchain {
    pub(super) latex: PathBuf,
    pub(super) dvipng: PathBuf,
    pub(super) pdflatex: PathBuf,
    pub(super) pdftocairo: PathBuf,
}

pub(super) const TOOLCHAIN_MISSING_ERROR: &str =
    "no TeX toolchain found (need latex + dvipng, or pdflatex + pdftocairo)";

#[cfg(test)]
thread_local! {
    static TOOLCHAIN_MISSING_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn with_toolchain_missing_override<T>(missing: bool, f: impl FnOnce() -> T) -> T {
    TOOLCHAIN_MISSING_OVERRIDE.with(|cell| {
        let previous = cell.replace(Some(missing));
        let result = f();
        cell.set(previous);
        result
    })
}

fn executable_on_path(command: &Path) -> bool {
    if command.components().count() > 1 {
        return command.is_file();
    }
    let Some(paths) = jcode_env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(command);
        candidate.is_file() || (cfg!(windows) && candidate.with_extension("exe").is_file())
    })
}

/// True when image-mode LaTeX can never succeed because neither the DVI nor
/// the PDF toolchain is installed. Cached for the process lifetime: this runs
/// on the draw path and `PATH` probing is not free.
pub(super) fn toolchain_missing() -> bool {
    #[cfg(test)]
    if let Some(missing) = TOOLCHAIN_MISSING_OVERRIDE.with(std::cell::Cell::get) {
        return missing;
    }
    static MISSING: OnceLock<bool> = OnceLock::new();
    *MISSING.get_or_init(|| {
        let toolchain = Toolchain::from_environment();
        let dvi = executable_on_path(&toolchain.latex) && executable_on_path(&toolchain.dvipng);
        let pdf =
            executable_on_path(&toolchain.pdflatex) && executable_on_path(&toolchain.pdftocairo);
        !dvi && !pdf
    })
}

impl Toolchain {
    pub(super) fn from_environment() -> Self {
        Self {
            latex: jcode_env::var_os("JCODE_LATEX_COMMAND")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("latex")),
            dvipng: jcode_env::var_os("JCODE_DVIPNG_COMMAND")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("dvipng")),
            pdflatex: jcode_env::var_os("JCODE_PDFLATEX_COMMAND")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("pdflatex")),
            pdftocairo: jcode_env::var_os("JCODE_PDFTOCAIRO_COMMAND")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("pdftocairo")),
        }
    }
}

/// Load an already-rendered artifact from the on-disk cache without invoking
/// any external command.
pub(super) fn cached_artifact(source: &str, display: bool, dpi: u16) -> Result<Artifact, String> {
    validate_source(source)?;
    let dir = cache_dir()?;
    let cache_path = dir.join(format!("{:016x}.png", cache_key(source, display, dpi)));
    load_artifact(&cache_path)
}

#[derive(Debug)]
pub(super) struct Artifact {
    pub(super) path: PathBuf,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) fn render_dpi(font_size: Option<(u16, u16)>) -> u16 {
    let Some((_, cell_height)) = font_size else {
        return FALLBACK_RENDER_DPI;
    };
    // Computer Modern's visible ink is roughly 8/72 of the requested DPI for
    // ordinary 10pt symbols. Nine DPI per terminal-row pixel therefore keeps
    // simple math close to one full row of ink instead of letting it become
    // smaller as users increase their terminal font size. Quantizing avoids
    // producing redundant cache entries for tiny geometry differences.
    let raw = cell_height
        .max(1)
        .saturating_mul(DPI_PER_CELL_PIXEL)
        .clamp(MIN_RENDER_DPI, MAX_RENDER_DPI);
    raw.saturating_add(DPI_QUANTUM / 2) / DPI_QUANTUM * DPI_QUANTUM
}

pub(super) fn render_artifact(
    source: &str,
    display: bool,
    dpi: u16,
    toolchain: &Toolchain,
) -> Result<Artifact, String> {
    #[cfg(test)]
    TEST_TOOLCHAIN_RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    render_artifact_in(source, display, dpi, toolchain, &cache_dir()?)
}

pub(super) fn render_artifact_in(
    source: &str,
    display: bool,
    dpi: u16,
    toolchain: &Toolchain,
    cache_dir: &Path,
) -> Result<Artifact, String> {
    validate_source(source)?;
    fs::create_dir_all(cache_dir).map_err(|e| format!("create LaTeX cache: {e}"))?;
    let cache_path = cache_dir.join(format!("{:016x}.png", cache_key(source, display, dpi)));
    if let Ok(artifact) = load_artifact(&cache_path) {
        return Ok(artifact);
    }

    let work = tempfile::Builder::new()
        .prefix("jcode-latex-")
        .tempdir()
        .map_err(|e| format!("create LaTeX workspace: {e}"))?;
    let tex_path = work.path().join("formula.tex");
    fs::write(&tex_path, latex_document(source, display))
        .map_err(|e| format!("write LaTeX source: {e}"))?;

    let dpi_arg = dpi.to_string();
    let foreground_arg = dvipng_rgb_arg(FOREGROUND);
    let dvi_result = run_command(
        &toolchain.latex,
        [
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-no-shell-escape",
            "formula.tex",
        ],
        work.path(),
    )
    .and_then(|_| {
        run_command(
            &toolchain.dvipng,
            [
                "-D",
                dpi_arg.as_str(),
                "-T",
                "tight",
                "-bg",
                "Transparent",
                "-fg",
                foreground_arg.as_str(),
                "-o",
                "formula.png",
                "formula.dvi",
            ],
            work.path(),
        )
    });
    if let Err(dvi_error) = dvi_result {
        render_with_pdf_toolchain(toolchain, work.path(), dpi).map_err(|pdf_error| {
            format!("DVI renderer failed ({dvi_error}); PDF renderer failed ({pdf_error})")
        })?;
    }

    let rendered = work.path().join("formula.png");
    load_artifact(&rendered)?;
    let temporary_cache_path = cache_path.with_extension(format!("{}.tmp", std::process::id()));
    fs::copy(&rendered, &temporary_cache_path).map_err(|e| format!("cache rendered LaTeX: {e}"))?;
    if let Err(error) = fs::rename(&temporary_cache_path, &cache_path) {
        if !cache_path.exists() {
            let _ = fs::remove_file(&temporary_cache_path);
            return Err(format!("publish rendered LaTeX: {error}"));
        }
        let _ = fs::remove_file(&temporary_cache_path);
    }
    load_artifact(&cache_path)
}

pub(super) fn dvipng_rgb_arg((red, green, blue): (u8, u8, u8)) -> String {
    // dvipng uses the dvips color syntax, whose RGB components are in 0..=1.
    // Passing byte values such as `255 255 255` wraps to almost-black output.
    format!(
        "rgb {:.6} {:.6} {:.6}",
        f32::from(red) / 255.0,
        f32::from(green) / 255.0,
        f32::from(blue) / 255.0
    )
}

fn render_with_pdf_toolchain(
    toolchain: &Toolchain,
    working_dir: &Path,
    dpi: u16,
) -> Result<(), String> {
    run_command(
        &toolchain.pdflatex,
        [
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-no-shell-escape",
            "formula.tex",
        ],
        working_dir,
    )?;
    let dpi_arg = dpi.to_string();
    run_command(
        &toolchain.pdftocairo,
        [
            "-png",
            "-singlefile",
            "-r",
            dpi_arg.as_str(),
            "formula.pdf",
            "formula",
        ],
        working_dir,
    )?;
    recolor_and_crop(&working_dir.join("formula.png"), dpi)
}

fn recolor_and_crop(path: &Path, dpi: u16) -> Result<(), String> {
    let image = image::open(path)
        .map_err(|e| format!("read PDF-rendered LaTeX PNG: {e}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for (x, y, pixel) in image.enumerate_pixels() {
        let luminance =
            (u16::from(pixel[0]) * 54 + u16::from(pixel[1]) * 183 + u16::from(pixel[2]) * 19) / 256;
        if pixel[3] > 0 && luminance < 250 {
            bounds = Some(match bounds {
                Some((min_x, min_y, max_x, max_y)) => {
                    (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
                }
                None => (x, y, x, y),
            });
        }
    }
    let (min_x, min_y, max_x, max_y) =
        bounds.ok_or_else(|| "rendered formula is blank".to_string())?;
    let padding = u32::from(dpi).saturating_mul(4).div_ceil(180).max(4);
    let left = min_x.saturating_sub(padding);
    let top = min_y.saturating_sub(padding);
    let right = max_x.saturating_add(padding).min(width.saturating_sub(1));
    let bottom = max_y.saturating_add(padding).min(height.saturating_sub(1));
    let mut cropped = image::imageops::crop_imm(
        &image,
        left,
        top,
        right.saturating_sub(left).saturating_add(1),
        bottom.saturating_sub(top).saturating_add(1),
    )
    .to_image();
    for pixel in cropped.pixels_mut() {
        let luminance =
            (u16::from(pixel[0]) * 54 + u16::from(pixel[1]) * 183 + u16::from(pixel[2]) * 19) / 256;
        let alpha = 255u16.saturating_sub(luminance) as u8;
        *pixel = image::Rgba([FOREGROUND.0, FOREGROUND.1, FOREGROUND.2, alpha]);
    }
    cropped
        .save(path)
        .map_err(|e| format!("write cropped LaTeX PNG: {e}"))
}

fn cache_dir() -> Result<PathBuf, String> {
    jcode_env::cache_dir()
        .map(|path| path.join("jcode").join("latex"))
        .ok_or_else(|| "no user cache directory is available".to_string())
}

fn load_artifact(path: &Path) -> Result<Artifact, String> {
    let image = image::open(path).map_err(|e| format!("read rendered LaTeX PNG: {e}"))?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err("rendered LaTeX PNG is empty".to_string());
    }
    Ok(Artifact {
        path: path.to_path_buf(),
        width,
        height,
    })
}

fn run_command<const N: usize>(
    executable: &Path,
    args: [&str; N],
    working_dir: &Path,
) -> Result<(), String> {
    let output_path = working_dir.join(".jcode-command-output.log");
    let stdout = File::create(&output_path)
        .map_err(|e| format!("create {} diagnostics: {e}", executable.display()))?;
    let stderr = stdout
        .try_clone()
        .map_err(|e| format!("capture {} diagnostics: {e}", executable.display()))?;
    let mut child = jcode_env::command(executable)
        .args(args)
        .current_dir(working_dir)
        .env("openin_any", "p")
        .env("openout_any", "p")
        .env("TEXMFOUTPUT", working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map_err(|e| format!("start {}: {e}", executable.display()))?;
    match child
        .wait_timeout(COMMAND_TIMEOUT)
        .map_err(|e| format!("wait for {}: {e}", executable.display()))?
    {
        Some(status) if status.success() => {
            let _ = fs::remove_file(&output_path);
            Ok(())
        }
        Some(status) => Err(format!(
            "{} exited with {status}: {}",
            executable.display(),
            command_diagnostics(&output_path)
        )),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!("{} timed out", executable.display()))
        }
    }
}

fn command_diagnostics(path: &Path) -> String {
    const MAX_DIAGNOSTIC_BYTES: usize = 4 * 1024;
    let Ok(output) = fs::read(path) else {
        return "no diagnostic output".to_string();
    };
    let start = output.len().saturating_sub(MAX_DIAGNOSTIC_BYTES);
    String::from_utf8_lossy(&output[start..])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn cache_key(source: &str, display: bool, dpi: u16) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    RENDERER_VERSION.hash(&mut hasher);
    source.hash(&mut hasher);
    display.hash(&mut hasher);
    dpi.hash(&mut hasher);
    FOREGROUND.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn latex_document(source: &str, display: bool) -> String {
    let source = source.trim();
    let math = if display {
        format!("\\[\\displaystyle\n{source}\n\\]")
    } else {
        format!("${source}$")
    };
    format!(
        "\\documentclass{{article}}\n\\pagestyle{{empty}}\n\\usepackage{{amsmath,amssymb}}\n\\begin{{document}}\n\\noindent {math}\n\\end{{document}}\n"
    )
}

pub(super) fn validate_source(source: &str) -> Result<(), String> {
    if source.trim().is_empty() {
        return Err("LaTeX source is empty".to_string());
    }
    if source.len() > MAX_SOURCE_BYTES {
        return Err(format!("LaTeX source exceeds {MAX_SOURCE_BYTES} bytes"));
    }
    let lowered = source.to_ascii_lowercase();
    const FORBIDDEN: &[&str] = &[
        "\\input",
        "\\include",
        "\\openin",
        "\\openout",
        "\\read",
        "\\write",
        "\\immediate",
        "\\usepackage",
        "\\documentclass",
        "\\special",
        "\\catcode",
    ];
    if let Some(command) = FORBIDDEN.iter().find(|command| lowered.contains(**command)) {
        return Err(format!("unsafe LaTeX command is not allowed: {command}"));
    }
    Ok(())
}
