// Purpose: Rasterize the report SVG and encode the resulting pixels as PNG bytes.
// Invariants: Reuse the system font database and preserve parse, allocation and encoding error context.
// Outbound module/file tree:
// crates/jcode-productivity-core/src/png.rs
// ├── crates/jcode-productivity-core/src/dashboard.rs
// ├── crates/jcode-productivity-core/src/model.rs
// ├── external: anyhow [runtime]
// ├── external: resvg [runtime]
// ├── external: std [runtime]
// └── external: usvg [runtime]
// Inbound consuming file tree:
// crates/jcode-productivity-core/src/png.rs
// └── crates/jcode-productivity-core/src/lib.rs
use crate::dashboard::render_svg;
use crate::model::ProductivityReport;
use anyhow::{Context, Result};
use std::sync::{Arc, LazyLock};

static FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// Rasterize the dashboard SVG to PNG bytes.
pub(super) fn render_png(r: &ProductivityReport) -> Result<Vec<u8>> {
    let svg = render_svg(r);
    let opt = usvg::Options {
        font_family: "Inter".to_string(),
        fontdb: FONT_DB.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &opt).context("parse dashboard svg")?;
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .context("allocate dashboard pixmap")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().context("encode dashboard png")
}
