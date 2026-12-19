// Purpose: Load path-checked source pixels and prepare scaled variants for inline drawing.
// Invariants: Reuse exact cell geometry and release the original once a fitted copy owns the pixels.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// └── external: image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// └── crates/jcode-tui-mermaid/src/pinned_viewport.rs
use super::*;

pub(super) fn load_source_image(hash: u64, path: &Path) -> Option<Arc<DynamicImage>> {
    if let Ok(mut cache) = SOURCE_CACHE.lock()
        && let Some(img) = cache.get(hash, path)
    {
        return Some(img);
    }

    let Ok(img) = image::open(path) else {
        return None;
    };
    if let Ok(mut cache) = SOURCE_CACHE.lock() {
        return Some(cache.insert(hash, path.to_path_buf(), img));
    }
    Some(Arc::new(img))
}

/// Drop a decoded source once a stable Kitty fit transmission has been built.
/// The terminal retains the transmitted pixels and the on-disk cache retains
/// the source bytes, so keeping the full decoded image as well only adds tens of
/// MiB to long screenshot-heavy conversations.
pub(super) fn release_source_image(hash: u64, path: &Path) {
    if let Ok(mut cache) = SOURCE_CACHE.lock() {
        cache.remove_if_path(hash, path);
    }
}

fn fitted_source_key(
    hash: u64,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> FittedSourceKey {
    FittedSourceKey {
        hash,
        target_cols,
        target_rows,
        font_size,
    }
}

/// A fitted source is draw-ready when either its scaled variant is cached or
/// the decoded original already fits the target and therefore needs no resize.
pub(super) fn fitted_source_is_ready(
    hash: u64,
    source_path: &Path,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> bool {
    let key = fitted_source_key(hash, target_cols, target_rows, font_size);
    if let Ok(mut cache) = FITTED_SOURCE_CACHE.lock()
        && cache.get(key, source_path).is_some()
    {
        return true;
    }

    let max_w_px = (target_cols as u32).saturating_mul(font_size.0.max(1) as u32);
    let max_h_px = (target_rows as u32).saturating_mul(font_size.1.max(1) as u32);
    SOURCE_CACHE.lock().is_ok_and(|cache| {
        cache.entries.get(&hash).is_some_and(|entry| {
            entry.path == source_path
                && entry.image.width() <= max_w_px
                && entry.image.height() <= max_h_px
        })
    })
}

pub(super) fn load_fitted_source(
    hash: u64,
    source_path: &Path,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> Option<Arc<DynamicImage>> {
    let key = fitted_source_key(hash, target_cols, target_rows, font_size);
    if let Ok(mut cache) = FITTED_SOURCE_CACHE.lock()
        && let Some(image) = cache.get(key, source_path)
    {
        return Some(image);
    }

    let source = load_source_image(hash, source_path)?;
    let scaled = match scale_to_fit_box(source.as_ref(), target_cols, target_rows, font_size) {
        Cow::Borrowed(_) => return Some(source),
        Cow::Owned(image) => image,
    };
    let fitted = {
        let Ok(mut cache) = FITTED_SOURCE_CACHE.lock() else {
            return None;
        };
        cache.insert(key, source_path.to_path_buf(), scaled)
    };
    drop(source);
    // The fitted variant now owns the pixels needed for scrolling. Keeping the
    // full decoded original as well would double the resident cost.
    release_source_image(hash, source_path);
    Some(fitted)
}

pub(super) fn div_ceil_u32_local(value: u32, divisor: u32) -> u32 {
    value
        .saturating_add(divisor.saturating_sub(1))
        .checked_div(divisor)
        .unwrap_or(value)
}

pub(super) fn cell_rect_for_image(img: &DynamicImage, font_size: (u16, u16)) -> (u16, u16) {
    (
        div_ceil_u32_local(img.width().max(1), font_size.0.max(1) as u32).min(u16::MAX as u32)
            as u16,
        div_ceil_u32_local(img.height().max(1), font_size.1.max(1) as u32).min(u16::MAX as u32)
            as u16,
    )
}

/// Scale a source image once to fit a `(cols, rows)` cell box at `font_size`,
/// preserving aspect ratio. Returns a clone when the source already fits.
pub(super) fn scale_to_fit_box<'a>(
    source: &'a DynamicImage,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> Cow<'a, DynamicImage> {
    let max_w_px = (target_cols as u32).saturating_mul(font_size.0.max(1) as u32);
    let max_h_px = (target_rows as u32).saturating_mul(font_size.1.max(1) as u32);
    // Reuse only when the source already occupies exactly the requested cell
    // geometry. Expanded Mermaid placeholders deliberately exceed the native
    // PNG size; treating "smaller than the box" as already fitted left the
    // native image at the top with blank placeholder rows underneath.
    if cell_rect_for_image(source, font_size) == (target_cols, target_rows) {
        Cow::Borrowed(source)
    } else {
        Cow::Owned(source.resize(max_w_px, max_h_px, image::imageops::FilterType::Triangle))
    }
}

#[cfg(test)]
mod fit_box_tests {
    use super::*;

    #[test]
    fn expanded_fit_scales_up_to_fill_placeholder_rows() {
        let source = DynamicImage::new_rgba8(100, 100);
        let scaled = scale_to_fit_box(&source, 20, 20, (10, 10));

        assert!(matches!(scaled, Cow::Owned(_)));
        assert_eq!(cell_rect_for_image(&scaled, (10, 10)), (20, 20));
    }
}
