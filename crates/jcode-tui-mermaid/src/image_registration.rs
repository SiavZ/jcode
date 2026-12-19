// Purpose: Register local Markdown, external and encoded images in the shared rendition index.
// Invariants: Key SVGs by content, restrict resource resolution and bound the path registry used after eviction.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// ├── external: base64 [runtime]
// ├── external: image [runtime]
// ├── external: ratatui [runtime]
// ├── external: resvg [runtime]
// └── external: usvg [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// └── crates/jcode-tui-mermaid/src/mermaid_runtime/protocol_tests.rs
use super::*;

/// Look up a cached PNG for the given mermaid content hash.
/// Returns (path, width, height) if a cached render exists on disk.
pub fn get_cached_png(hash: u64) -> Option<(PathBuf, u32, u32)> {
    let diagram = get_cached_diagram(hash, None)?;
    Some((diagram.path, diagram.width, diagram.height))
}

/// Register a local markdown image, rasterizing SVGs for terminal protocols.
/// SVG cache keys include the source bytes so edited graphs never reuse old pixels.
pub fn register_markdown_image(path: &Path) -> Option<u64> {
    register_markdown_image_with_dims(path).map(|(hash, _, _)| hash)
}

/// Register a local Markdown image (raster or SVG) in the render cache and
/// return `(hash, width, height)` in pixels so inline chat renderers can size
/// the terminal placeholder box accurately.
pub fn register_markdown_image_with_dims(path: &Path) -> Option<(u64, u32, u32)> {
    if !path.extension()?.eq_ignore_ascii_case("svg") {
        let (width, height) = image::image_dimensions(path).map_or_else(
            |error| {
                crate::log_info(&format!("Markdown image dimensions unavailable: {error}"));
                None
            },
            Some,
        )?;
        let hash = register_external_image(path, width, height);
        return Some((hash, width, height));
    }

    let bytes = fs::read(path).map_or_else(
        |error| {
            crate::log_info(&format!("Markdown image read failed: {error}"));
            None
        },
        Some,
    )?;
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let content_hash = hasher.finish();
    let output = RENDER_CACHE
        .lock()
        .map_or_else(
            |error| {
                crate::log_info(&format!("Markdown image cache lock failed: {error}"));
                None
            },
            Some,
        )?
        .cache_dir
        .join(format!("{content_hash:016x}_external_svg.png"));
    if !output.exists() {
        // Do not resolve external resources in document-supplied SVGs.
        let options = usvg::Options {
            fontdb: SVG_FONT_DB.clone(),
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_string: Box::new(|_, _| None),
                ..Default::default()
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_data(&bytes, &options).map_or_else(
            |error| {
                crate::log_info(&format!("Markdown SVG parse failed: {error}"));
                None
            },
            Some,
        )?;
        let size = tree.size().to_int_size();
        // Bound allocations for malformed or unexpectedly large documents.
        if u64::from(size.width()) * u64::from(size.height()) > 32_000_000 {
            return None;
        }
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::default(),
            &mut pixmap.as_mut(),
        );
        pixmap.save_png(&output).map_or_else(
            |error| {
                crate::log_info(&format!("Markdown SVG cache write failed: {error}"));
                None
            },
            Some,
        )?;
    }
    let (width, height) = image::image_dimensions(&output).map_or_else(
        |error| {
            crate::log_info(&format!("Markdown SVG dimensions unavailable: {error}"));
            None
        },
        Some,
    )?;
    let hash = register_external_image(&output, width, height);
    Some((hash, width, height))
}

/// Register an external image file (e.g. from file_read) in the render cache
/// so it can be displayed with render_image_widget_fit/render_image_widget.
/// Returns the hash used for rendering.
pub fn register_external_image(path: &Path, width: u32, height: u32) -> u64 {
    use std::hash::{Hash as _, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    path.hash(&mut hasher);
    let hash = hasher.finish();

    if let Ok(mut cache) = RENDER_CACHE.lock() {
        cache.insert(
            hash,
            RenderProfile::default(),
            CachedDiagram {
                path: path.to_path_buf(),
                width,
                height,
            },
        );
    }
    remember_external_image_path(hash, path);
    hash
}

/// Bound for the external-image path registry. Entries are just a hash and a
/// path, so this stays far below the memory cost of the render cache itself
/// while covering every rendered formula in a long transcript.
const EXTERNAL_IMAGE_PATHS_MAX: usize = 8192;

/// Paths of externally rendered images (LaTeX formulas, `read` of an image
/// file) keyed by their render-cache hash.
///
/// `RENDER_CACHE` is an LRU bounded at `RENDER_CACHE_MAX` entries and it is the
/// only thing that knows where an external image lives on disk. Inline pasted
/// images and mermaid diagrams can both be recovered after eviction (staged
/// payload / `{hash}_inline.*` / `{hash}_w*.png` filenames), but an external
/// image's cache file is named by content, not by hash, so an evicted entry
/// used to be unrecoverable: the placeholder rows stayed reserved and the
/// formula silently disappeared for the rest of the session. This side table
/// keeps the hash -> path mapping alive so eviction is recoverable.
type ExternalImagePaths = (HashMap<u64, PathBuf>, VecDeque<u64>);

static EXTERNAL_IMAGE_PATHS: LazyLock<Mutex<ExternalImagePaths>> =
    LazyLock::new(|| Mutex::new((HashMap::new(), VecDeque::new())));

fn remember_external_image_path(hash: u64, path: &Path) {
    let Ok(mut registry) = EXTERNAL_IMAGE_PATHS.lock() else {
        return;
    };
    let (paths, order) = &mut *registry;
    if paths.insert(hash, path.to_path_buf()).is_none() {
        order.push_back(hash);
    }
    while order.len() > EXTERNAL_IMAGE_PATHS_MAX {
        if let Some(oldest) = order.pop_front() {
            paths.remove(&oldest);
        }
    }
}

/// Re-register an external image evicted from the render cache, using the
/// remembered on-disk path. Returns `(hash, width, height)` when the file still
/// exists and decodes.
pub fn rediscover_external_image(hash: u64) -> Option<(u64, u32, u32)> {
    let path = EXTERNAL_IMAGE_PATHS
        .lock()
        .map_or(None, |registry| registry.0.get(&hash).cloned())?;
    if !path.exists() {
        return None;
    }
    let Ok(image) = image::open(&path) else {
        return None;
    };
    let (width, height) = image.dimensions();
    if let Ok(mut source) = SOURCE_CACHE.lock() {
        source.insert(hash, path.clone(), image);
    }
    if let Ok(mut cache) = RENDER_CACHE.lock() {
        cache.insert(
            hash,
            RenderProfile::default(),
            CachedDiagram {
                path,
                width,
                height,
            },
        );
        return Some((hash, width, height));
    }
    None
}

pub fn register_inline_image(media_type: &str, data_b64: &str) -> Option<(u64, u32, u32)> {
    use std::hash::{Hash as _, Hasher};

    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data_b64) else {
        return None;
    };

    let mut hasher = std::hash::DefaultHasher::new();
    media_type.hash(&mut hasher);
    bytes.hash(&mut hasher);
    let hash = hasher.finish();

    if let Ok(mut cache) = RENDER_CACHE.lock() {
        if let Some(existing) = cache.get(hash, None, Some(RenderProfile::default())) {
            return Some((hash, existing.width, existing.height));
        }

        let Ok(image) = image::load_from_memory(&bytes) else {
            return None;
        };
        let (width, height) = image.dimensions();
        let ext = inline_image_extension(media_type);
        let path = cache
            .cache_dir
            .join(format!("{:016x}_inline.{}", hash, ext));
        if !path.exists() && fs::write(&path, &bytes).is_err() {
            return None;
        }
        cache.insert(
            hash,
            RenderProfile::default(),
            CachedDiagram {
                path,
                width,
                height,
            },
        );
        return Some((hash, width, height));
    }

    None
}

fn inline_image_extension(media_type: &str) -> &'static str {
    match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        _ => "img",
    }
}

pub fn error_lines_for(hash: u64) -> Option<Vec<Line<'static>>> {
    let message = RENDER_ERRORS
        .lock()
        .map_or(None, |errors| errors.get(&hash).cloned());
    message.map(|msg| error_to_lines(&msg))
}
