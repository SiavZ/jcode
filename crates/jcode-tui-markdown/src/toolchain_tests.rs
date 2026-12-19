// Purpose: Exercise missing, stubbed and installed TeX conversion paths and cached artifact reuse.
// Invariants: Isolate generated files and run installed-tool checks only when the corresponding commands exist.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/toolchain_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── external: image [test]
// └── external: tempfile [test]
use crate::latex_toolchain::*;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;

#[test]
fn missing_toolchain_returns_an_error_without_panicking() {
    let cache = tempfile::tempdir().unwrap();
    let missing = PathBuf::from("/definitely/missing/jcode-latex-command");
    let result = render_artifact_in(
        "unique_missing_toolchain_test_4815162342",
        false,
        240,
        &Toolchain {
            latex: missing.clone(),
            dvipng: missing.clone(),
            pdflatex: missing.clone(),
            pdftocairo: missing,
        },
        cache.path(),
    );
    assert!(result.is_err());
}

#[cfg(unix)]
#[test]
fn toolchain_output_is_validated_cached_and_reused() {
    use image::{ImageBuffer, Rgba};
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let fixture = root.path().join("fixture.png");
    ImageBuffer::from_pixel(7, 3, Rgba([130u8, 210, 235, 255]))
        .save(&fixture)
        .unwrap();
    let latex = root.path().join("latex-ok");
    let dvipng = root.path().join("dvipng-ok");
    fs::write(&latex, "#!/bin/sh\n: > formula.dvi\n").unwrap();
    fs::write(
        &dvipng,
        format!("#!/bin/sh\ncp '{}' formula.png\n", fixture.display()),
    )
    .unwrap();
    fs::set_permissions(&latex, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&dvipng, fs::Permissions::from_mode(0o755)).unwrap();
    let cache = root.path().join("cache");
    let artifact = render_artifact_in(
        r"\frac{x+1}{y}",
        true,
        240,
        &Toolchain {
            latex,
            dvipng,
            pdflatex: PathBuf::from("/unused/pdflatex"),
            pdftocairo: PathBuf::from("/unused/pdftocairo"),
        },
        &cache,
    )
    .unwrap();
    assert_eq!((artifact.width, artifact.height), (7, 3));
    assert!(artifact.path.starts_with(&cache));

    let missing = PathBuf::from("/definitely/missing/jcode-latex-command");
    let cached = render_artifact_in(
        r"\frac{x+1}{y}",
        true,
        240,
        &Toolchain {
            latex: missing.clone(),
            dvipng: missing.clone(),
            pdflatex: missing.clone(),
            pdftocairo: missing,
        },
        &cache,
    )
    .expect("the second render should use the validated PNG cache");
    assert_eq!((cached.width, cached.height), (7, 3));
    assert_eq!(cached.path, artifact.path);
}

#[cfg(unix)]
#[test]
fn pdf_fallback_crops_recolors_and_produces_a_cached_png() {
    use image::{ImageBuffer, Rgba};
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let fixture = root.path().join("pdf-page.png");
    let mut page = ImageBuffer::from_pixel(20, 10, Rgba([255u8, 255, 255, 255]));
    for y in 2..=6 {
        for x in 5..=10 {
            page.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    page.save(&fixture).unwrap();

    let failing_latex = root.path().join("latex-fail");
    let unused_dvipng = root.path().join("dvipng-unused");
    let pdflatex = root.path().join("pdflatex-ok");
    let pdftocairo = root.path().join("pdftocairo-ok");
    fs::write(&failing_latex, "#!/bin/sh\nexit 1\n").unwrap();
    fs::write(&unused_dvipng, "#!/bin/sh\nexit 99\n").unwrap();
    fs::write(&pdflatex, "#!/bin/sh\n: > formula.pdf\n").unwrap();
    fs::write(
        &pdftocairo,
        format!("#!/bin/sh\ncp '{}' formula.png\n", fixture.display()),
    )
    .unwrap();
    for path in [&failing_latex, &unused_dvipng, &pdflatex, &pdftocairo] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let artifact = render_artifact_in(
        r"x^2 + \alpha",
        false,
        240,
        &Toolchain {
            latex: failing_latex,
            dvipng: unused_dvipng,
            pdflatex,
            pdftocairo,
        },
        &root.path().join("cache"),
    )
    .unwrap();
    assert!(artifact.width < 20, "white page margins should be cropped");
    assert!(artifact.height <= 10);
    let rendered = image::open(&artifact.path).unwrap().into_rgba8();
    assert!(rendered.pixels().any(|pixel| pixel[3] == 255));
    assert!(rendered.pixels().all(|pixel| {
        [pixel[0], pixel[1], pixel[2]] == [FOREGROUND.0, FOREGROUND.1, FOREGROUND.2]
    }));
}

#[test]
fn installed_toolchain_renders_gaussian_integral_when_available() {
    let toolchain = Toolchain::from_environment();
    let has_pdf_fallback = jcode_env::command(&toolchain.pdflatex)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
        && jcode_env::command(&toolchain.pdftocairo)
            .arg("-v")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
    if !has_pdf_fallback {
        return;
    }
    let cache = tempfile::tempdir().unwrap();
    let artifact = render_artifact_in(
        "\n\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}\n",
        true,
        312,
        &toolchain,
        cache.path(),
    )
    .expect("installed PDF toolchain should render the Gaussian integral");
    assert!(artifact.width > 0 && artifact.height > 0);
}

#[test]
fn installed_toolchain_scales_simple_math_for_tall_terminal_cells_when_available() {
    let toolchain = Toolchain::from_environment();
    let has_pdf_fallback = jcode_env::command(&toolchain.pdflatex)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
        && jcode_env::command(&toolchain.pdftocairo)
            .arg("-v")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
    if !has_pdf_fallback {
        return;
    }

    let cache = tempfile::tempdir().unwrap();
    let baseline = render_artifact_in("x", false, 180, &toolchain, cache.path())
        .expect("installed toolchain should render baseline inline math");
    let readable = render_artifact_in("x", false, 312, &toolchain, cache.path())
        .expect("installed toolchain should render cell-aware inline math");

    assert!(readable.width > baseline.width);
    assert!(readable.height > baseline.height);
    assert!(
        readable.height * 10 >= baseline.height * 14,
        "312 DPI should materially increase ink height: baseline={} readable={}",
        baseline.height,
        readable.height
    );
}
