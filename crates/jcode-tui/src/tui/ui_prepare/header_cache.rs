// Purpose: Prepare the transcript header and reuse it until its inputs change.
// Invariants: An entry expires after a short time, and a secondary render has its own slot.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/header_cache.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// └── external: std [runtime]
use super::*;

/// TTL + cheap-signature cache for the prepared (built + wrapped) header.
///
/// `build_persistent_header`/`build_header_lines` look cheap but are not: per
/// call they probe auth credential files (`AuthStatus::check_fast`), list and
/// deserialize every goal JSON for the goal badge, reload the project skill
/// overlay from disk, and stat release/binary channels for the update badges.
/// On this hardware that costs 30-50ms, and it ran on every full-prep cache
/// miss - i.e. on every streaming tick and every keystroke that changes the
/// input-derived cache key - which showed up directly as input lag
/// (TUI_SLOW_FRAME logs attributed 30-47ms of ~45ms slow frames to
/// `full_prep_header_ms`).
///
/// The header's inputs fall into two groups:
/// - cheap in-memory fields (model, session/server names, connection type,
///   mcp list, ...) - hashed into a signature so changes rebuild immediately;
/// - disk-backed surfaces (auth line, goal badge, skills list, update
///   badges, changelog) - refreshed only when the TTL lapses, since they
///   change rarely and independently of the render loop.
///
/// The TTL is sized to the *data*, not the frame rate. A 1s TTL made the
/// header cost bimodal: cache hits were <1ms, but every lapse paid the full
/// disk-probe rebuild (measured p50 48ms, max 273ms in TUI_SLOW_FRAME logs).
/// Since `AuthStatus` already self-caches for 30-60s, ~29 of every 30
/// second-boundary rebuilds re-walked goals, skills, and update badges only to
/// produce a byte-identical header. Matching the auth cache floor keeps the
/// refresh cadence meaningful while removing the redundant rebuilds; anything
/// a user can change from inside the TUI is already covered by the signature
/// and still repaints immediately.
pub(super) const HEADER_PREP_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) struct HeaderPrepCacheState {
    pub(super) signature: u64,
    pub(super) built_at: Instant,
    pub(super) prepared: (Arc<PreparedMessages>, usize),
}

pub(super) fn header_prep_cache() -> &'static std::sync::Mutex<Option<HeaderPrepCacheState>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<HeaderPrepCacheState>>> =
        std::sync::OnceLock::new();
    // Single-slot cache: a secondary (preview) render must not evict the live
    // session's header every frame, so it gets a slot of its own.
    static SECONDARY: std::sync::OnceLock<std::sync::Mutex<Option<HeaderPrepCacheState>>> =
        std::sync::OnceLock::new();
    if super::secondary_render_active() {
        return SECONDARY.get_or_init(|| std::sync::Mutex::new(None));
    }
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Drop the prepared-header cache so the next frame re-probes the disk-backed
/// surfaces (auth inventory, skills, goal badge, update badges).
///
/// The TTL alone is sized for background drift. Actions taken *inside* the TUI
/// that change those surfaces - completing `/login`, adding an account,
/// reloading skills - must be reflected immediately rather than up to a full
/// TTL later, so they call this directly.
pub(crate) fn invalidate_header_prep_cache() {
    if let Ok(mut cache) = header_prep_cache().lock() {
        *cache = None;
    }
    // Prepared frames embed the header. Clearing only the header sub-cache
    // leaves an exact full-frame hit displaying old account dots and quotas.
    if let Ok(mut cache) = full_prep_cache().lock() {
        *cache = FullPrepCacheState::default();
    }
}

/// Hash of the header inputs that are cheap to read every frame. Anything
/// expensive (disk probes) is intentionally excluded and covered by the TTL.
fn header_prep_signature(app: &dyn TuiState, width: u16) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut hasher);
    app.provider_model().hash(&mut hasher);
    app.provider_name().hash(&mut hasher);
    app.session_display_name().hash(&mut hasher);
    app.server_display_name().hash(&mut hasher);
    app.server_display_version().hash(&mut hasher);
    app.server_display_icon().hash(&mut hasher);
    app.connection_type().hash(&mut hasher);
    app.upstream_provider().hash(&mut hasher);
    app.is_replay().hash(&mut hasher);
    app.is_remote_mode().hash(&mut hasher);
    app.is_canary().hash(&mut hasher);
    app.server_update_available().hash(&mut hasher);
    app.mcp_servers().hash(&mut hasher);
    app.connected_clients().hash(&mut hasher);
    app.server_sessions().len().hash(&mut hasher);
    app.working_dir().hash(&mut hasher);
    // The directory row renders `(branch)`. The branch arrives from the async
    // git probe, so without this the header kept the branch-less row until an
    // unrelated field changed (or the 30s TTL lapsed), and a `git switch` did
    // not show in the header at all.
    app.git_branch().hash(&mut hasher);
    // Include live hosted identity: an API key and an unknown credential both
    // have no OAuth label, but must not share an active marker or model tag.
    crate::auth::auth_status_generation().hash(&mut hasher);
    header::account_router_generation().hash(&mut hasher);
    app.confirmed_serverless_account_key().hash(&mut hasher);
    app.startup_oauth_account_label().hash(&mut hasher);
    // The goal badge renders the focused side-panel page title when a goal
    // page is focused; keying on it keeps focus changes instant.
    if let Some(page) = app.side_panel().focused_page() {
        page.id.hash(&mut hasher);
        page.title.hash(&mut hasher);
    }
    hasher.finish()
}

pub(super) fn prepare_header_cached(
    app: &dyn TuiState,
    width: u16,
) -> (Arc<PreparedMessages>, usize) {
    let build = || {
        let (mut all_header_lines, secondary_lines) = header::build_header_sections(app, width);
        let persistent = all_header_lines.len();
        all_header_lines.extend(secondary_lines);
        let prepared = Arc::new(wrap_lines(all_header_lines, &[], &[], &[], width));
        let rows = prepared
            .wrapped_line_map
            .partition_point(|line| line.raw_line < persistent);
        (prepared, rows)
    };

    if app.is_replay() || prep_cache_bypassed() {
        return build();
    }

    let signature = header_prep_signature(app, width);

    if let Ok(cache) = header_prep_cache().lock()
        && let Some(state) = cache.as_ref()
        && state.signature == signature
        && state.built_at.elapsed() < HEADER_PREP_CACHE_TTL
    {
        return state.prepared.clone();
    }

    let prepared = build();
    if let Ok(mut cache) = header_prep_cache().lock() {
        *cache = Some(HeaderPrepCacheState {
            signature,
            built_at: Instant::now(),
            prepared: prepared.clone(),
        });
    }
    prepared
}
