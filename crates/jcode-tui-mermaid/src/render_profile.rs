// Purpose: Quantize preferred aspect ratios for cache keys and establish thread-local render profiles.
// Invariants: Restore the previous profile when a nested scope exits or unwinds.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/render_profile.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// └── crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
use std::cell::Cell;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct RenderProfile {
    pub(super) preferred_aspect_per_mille: Option<u16>,
}

impl RenderProfile {
    fn from_preferred_aspect_ratio(ratio: Option<f32>) -> Self {
        let preferred_aspect_per_mille = ratio
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
            .map(|ratio| (ratio * 1000.0).round().clamp(100.0, 10_000.0) as u16);
        Self {
            preferred_aspect_per_mille,
        }
    }

    pub(super) fn preferred_aspect_ratio(self) -> Option<f32> {
        self.preferred_aspect_per_mille
            .map(|value| value as f32 / 1000.0)
    }

    #[cfg(feature = "renderer")]
    pub(super) fn cache_suffix(self) -> Option<String> {
        self.preferred_aspect_per_mille
            .map(|value| format!("_a{value}"))
    }
}

thread_local! {
    static RENDER_PROFILE_CONTEXT: Cell<RenderProfile> = Cell::new(RenderProfile::default());
}

pub(super) fn current_render_profile() -> RenderProfile {
    RENDER_PROFILE_CONTEXT.with(|profile| profile.get())
}

pub fn current_preferred_aspect_ratio_bucket() -> Option<u16> {
    current_render_profile().preferred_aspect_per_mille
}

pub fn preferred_aspect_ratio_bucket(ratio: Option<f32>) -> Option<u16> {
    RenderProfile::from_preferred_aspect_ratio(ratio).preferred_aspect_per_mille
}

struct RenderProfileGuard {
    previous: RenderProfile,
}

impl Drop for RenderProfileGuard {
    fn drop(&mut self) {
        RENDER_PROFILE_CONTEXT.with(|profile| profile.set(self.previous));
    }
}

fn push_render_profile(profile: RenderProfile) -> RenderProfileGuard {
    let previous = RENDER_PROFILE_CONTEXT.with(|current| {
        let previous = current.get();
        current.set(profile);
        previous
    });
    RenderProfileGuard { previous }
}

pub fn with_preferred_aspect_ratio<R>(ratio: Option<f32>, f: impl FnOnce() -> R) -> R {
    let _guard = push_render_profile(RenderProfile::from_preferred_aspect_ratio(ratio));
    f()
}
