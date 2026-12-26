// Purpose: Track anchors, settlement, visibility, overview rotation and recent swarm dock activity across frames.
// Invariants: Keep secondary renders separate. Clear anchors on a width change and release the state lock before drawing the selected page.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_settle.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/info_dock.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/widget_pass.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout.rs
// ├── crates/jcode-tui/src/tui/ui_tests/cloud_directories.rs
// ├── crates/jcode-tui/src/tui/ui_tests/resume_parity.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer/status_line.rs
// └── crates/jcode-tui/src/tui/ui_viewport.rs
use super::{InfoWidgetData, Margins, WidgetKind, WidgetPlacement, calculate_widget_height};
use ratatui::layout::Rect;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PAGE_SWITCH_SECONDS: u64 = 30;
/// State for a single widget instance
#[derive(Debug, Clone, Default)]
struct SingleWidgetState {
    /// Current page index (for widgets with multiple pages)
    page_index: usize,
    /// Last time the page advanced
    last_page_switch: Option<Instant>,
}

/// Global state for all widgets
#[derive(Debug, Clone)]
struct WidgetsState {
    /// Whether the user has disabled widgets
    enabled: bool,
    /// Per-widget state (keyed by WidgetKind)
    widget_states: HashMap<WidgetKind, SingleWidgetState>,
    /// Current placements (updated each frame)
    placements: Vec<WidgetPlacement>,
    /// Persistent widget anchors (HUD slot memory, including hidden-in-place ones)
    anchors: Vec<crate::tui::info_widget_layout::WidgetAnchor>,
    /// Settlement tracker: which transcript lines' negative space has stopped
    /// changing and may therefore host a *new* resident widget.
    settlement: crate::tui::info_widget_settle::SettlementTracker,
    /// Content width the current anchors were computed at. A width change means
    /// every transcript line re-wrapped, so anchors (keyed by absolute line) are
    /// meaningless and must be flushed for one clean global re-layout.
    anchors_area_width: u16,
    /// When the SwarmStatus dock was last engaged (placed or anchored). Lets the
    /// inline swarm strip keep standing down through brief dock dropouts instead
    /// of popping back for a few frames (which resizes the bottom chrome and
    /// bounces the transcript).
    swarm_dock_last_engaged: Option<Instant>,
    /// `scroll_top` of the previous placement pass and when it last changed.
    /// A scroll moves content under resident widgets just like streaming does,
    /// so it counts as churn for a short grace period.
    last_scroll_top: Option<usize>,
    last_scroll_change: Option<Instant>,
}

impl Default for WidgetsState {
    fn default() -> Self {
        Self {
            enabled: true,
            widget_states: HashMap::new(),
            placements: Vec::new(),
            anchors: Vec::new(),
            settlement: crate::tui::info_widget_settle::SettlementTracker::default(),
            anchors_area_width: 0,
            swarm_dock_last_engaged: None,
            last_scroll_top: None,
            last_scroll_change: None,
        }
    }
}

/// Widget state kept across frames. Secondary renders (resume preview) have
/// their own, so their placements and animations never disturb the live
/// session's widgets.
#[cfg(not(test))]
fn widgets_state(secondary: bool) -> &'static Mutex<Option<WidgetsState>> {
    static LIVE: Mutex<Option<WidgetsState>> = Mutex::new(None);
    static SECONDARY: Mutex<Option<WidgetsState>> = Mutex::new(None);
    if secondary { &SECONDARY } else { &LIVE }
}

/// Each test runs on its own thread and many draw without the render lock, so
/// one shared value let a test move the widgets of another between two frames.
/// The few bytes per test thread are leaked to keep the same guard type.
#[cfg(test)]
fn widgets_state(secondary: bool) -> &'static Mutex<Option<WidgetsState>> {
    thread_local! {
        static LIVE: &'static Mutex<Option<WidgetsState>> = Box::leak(Box::default());
        static SECONDARY: &'static Mutex<Option<WidgetsState>> = Box::leak(Box::default());
    }
    if secondary {
        SECONDARY.with(|state| *state)
    } else {
        LIVE.with(|state| *state)
    }
}

fn get_or_init_state() -> std::sync::MutexGuard<'static, Option<WidgetsState>> {
    let state = widgets_state(crate::tui::ui::secondary_render_active());
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(WidgetsState::default());
    }
    guard
}

/// Toggle widget visibility (user preference)
pub fn toggle_enabled() {
    let mut guard = get_or_init_state();
    if let Some(state) = guard.as_mut() {
        state.enabled = !state.enabled;
    }
}

/// Check if widget is enabled by user
pub fn is_enabled() -> bool {
    get_or_init_state()
        .as_ref()
        .map(|s| s.enabled)
        .unwrap_or(true)
}

/// Intersect the dock-gating `reliable` margin profile with the settlement
/// profile, so a *new* resident widget can only be placed next to transcript
/// lines whose negative space has stopped changing (never the streaming tail or
/// a re-rendering region). Also flushes all anchors when the content width
/// changes: a re-wrap moves every transcript line, so line-keyed anchors are
/// meaningless and one clean global re-layout is better than widgets drawn over
/// reflowed text.
pub fn apply_settlement(margins: &mut Margins, area_width: u16) {
    let mut guard = get_or_init_state();
    let Some(state) = guard.as_mut() else {
        return;
    };
    if state.anchors_area_width != area_width {
        state.anchors.clear();
        state.settlement.reset();
        state.anchors_area_width = area_width;
    }
    let settled = state.settlement.observe(margins, area_width);
    // A scroll moves content under resident widgets just like streaming does,
    // so it counts as churn for a short grace period after the last change.
    if state.last_scroll_top != Some(margins.scroll_top) {
        if state.last_scroll_top.is_some() {
            state.last_scroll_change = Some(Instant::now());
        }
        state.last_scroll_top = Some(margins.scroll_top);
    }
    margins.content_churning |= state
        .last_scroll_change
        .is_some_and(|at| at.elapsed() < SCROLL_CHURN_GRACE);
    // Settlement exists to keep new widgets off content that is still
    // re-rendering. It counts frames, but an idle client draws only one frame
    // per state change, so a layout change while idle (History adding the
    // `mcp:` header row) never accumulated the frames to settle: the free
    // space stayed "unsettled" and the Overview could not be re-homed until
    // some unrelated activity redrew a few times. When nothing is churning,
    // the current widths are already final.
    if !margins.content_churning {
        return;
    }
    intersect_widths(&mut margins.right_reliable, &settled.right);
    if margins.centered {
        intersect_widths(&mut margins.left_reliable, &settled.left);
    }
}

/// Per-row minimum of `dst` and `src`. If `dst` is empty (no look-ahead
/// profile), it becomes `src` so settlement still gates docking on its own.
fn intersect_widths(dst: &mut Vec<u16>, src: &[u16]) {
    if dst.is_empty() {
        *dst = src.to_vec();
        return;
    }
    for (row, d) in dst.iter_mut().enumerate() {
        *d = (*d).min(src.get(row).copied().unwrap_or(0));
    }
}

/// Calculate widget placements for multiple widgets
/// Returns a list of placements for widgets that fit
pub fn calculate_placements(
    messages_area: Rect,
    margins: &Margins,
    data: &InfoWidgetData,
) -> Vec<WidgetPlacement> {
    let mut guard = get_or_init_state();
    let state = match guard.as_mut() {
        Some(s) => s,
        None => return Vec::new(),
    };

    let outcome = super::calculate_placements_with_reflow(
        messages_area,
        margins,
        data,
        state.enabled,
        &state.anchors,
    );
    state.anchors = outcome.anchors;
    state.placements = outcome.visible.clone();
    if swarm_dock_engaged(state) {
        state.swarm_dock_last_engaged = Some(Instant::now());
    }
    outcome.visible
}

/// Repack when account or cloud details outgrow their resident slots and a
/// fresh layout can show the full panel.
pub(in crate::tui) fn calculate_placements_with_reflow(
    area: Rect,
    margins: &Margins,
    data: &InfoWidgetData,
    enabled: bool,
    anchors: &[crate::tui::info_widget_layout::WidgetAnchor],
) -> crate::tui::info_widget_layout::PlacementOutcome {
    use crate::tui::info_widget_layout::calculate_placements_anchored;
    let resident = calculate_placements_anchored(area, margins, data, enabled, anchors);
    if anchors.is_empty() {
        return resident;
    }
    if data.window_account.is_some() && !margins.content_churning {
        let shows_account = |outcome: &crate::tui::info_widget_layout::PlacementOutcome| {
            let fits = |kind| {
                outcome.visible.iter().any(|p| {
                    p.kind == kind
                        && p.rect.height
                            >= calculate_widget_height(kind, data, p.rect.width, u16::MAX)
                })
            };
            fits(WidgetKind::Overview)
                || (fits(WidgetKind::ModelInfo)
                    && (!data.has_data_for(WidgetKind::UsageLimits)
                        || fits(WidgetKind::UsageLimits)))
        };
        // Startup can leave short Runtime and Limits cards boxed in by Commits.
        // Repack once the complete account panel fits the settled transcript.
        if !shows_account(&resident) {
            let fresh = calculate_placements_anchored(area, margins, data, enabled, &[]);
            let preserves_interactive = resident.visible.iter().all(|p| {
                !matches!(p.kind, WidgetKind::Diagrams | WidgetKind::WorkspaceMap)
                    || fresh.visible.iter().any(|new| new.kind == p.kind)
            });
            if shows_account(&fresh) && preserves_interactive {
                return fresh;
            }
        }
    }
    if data.cloud_info.is_none() {
        return resident;
    }
    let Some(overview) = resident
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::Overview)
        .or_else(|| {
            anchors
                .iter()
                .map(|anchor| &anchor.placement)
                .find(|placement| placement.kind == WidgetKind::Overview)
        })
    else {
        return resident;
    };
    let needed =
        calculate_widget_height(WidgetKind::Overview, data, overview.rect.width, area.height);
    if overview.rect.height >= needed {
        return resident;
    }
    let fresh = calculate_placements_anchored(area, margins, data, enabled, &[]);
    let fits = fresh.visible.iter().any(|p| {
        p.kind == WidgetKind::Overview
            && p.rect.height
                >= calculate_widget_height(WidgetKind::Overview, data, p.rect.width, area.height)
    });
    let preserves = resident.visible.iter().all(|old| {
        old.kind == WidgetKind::CloudDirectories
            || fresh.visible.iter().any(|new| new.kind == old.kind)
    });
    if fits && preserves { fresh } else { resident }
}

/// How long after a scroll the transcript still counts as moving for resident
/// widgets: a covered slot during or just after a scroll is waited out in
/// place rather than re-homed.
const SCROLL_CHURN_GRACE: Duration = Duration::from_millis(1500);

/// How long the inline swarm strip keeps standing down after the SwarmStatus
/// dock disengages. The dock's placement naturally churns while content
/// streams past it (hidden-in-place blinks, anchor abandonment, re-homing a
/// few frames later). Each strip appearance adds a row to the bottom chrome
/// and shoves the whole transcript up, so reacting instantly turns that churn
/// into visible up/down flicker. Standing down through a short linger converts
/// the churn into "strip stays hidden"; a genuine dock removal only delays the
/// strip's return by this much, once.
#[cfg_attr(not(test), allow(dead_code))]
const SWARM_STRIP_STAND_DOWN_LINGER: Duration = Duration::from_millis(2000);

/// Whether the SwarmStatus dock widget is engaged: either actually placed, or
/// hidden-in-place behind a live anchor (a wide transcript line is momentarily
/// covering its slot and it will pop back into the same spot).
fn swarm_dock_engaged(state: &WidgetsState) -> bool {
    state.enabled
        && (state
            .placements
            .iter()
            .any(|p| p.kind == WidgetKind::SwarmStatus)
            || state
                .anchors
                .iter()
                .any(|a| a.placement.kind == WidgetKind::SwarmStatus))
}

/// Whether the inline swarm strip (above the status line) should stand down
/// because the SwarmStatus dock widget (margin HUD) is showing - or was very
/// recently showing - the same agents.
///
/// The strip is built before widget placement runs each frame, so this checks
/// the previous frame's state, like [`widget_visible_facts`]. Engagement
/// includes hidden-in-place anchors, and disengagement is debounced by
/// [`SWARM_STRIP_STAND_DOWN_LINGER`]: both exist so the dock's frame-to-frame
/// placement churn cannot toggle the strip row on and off, which resizes the
/// bottom chrome and makes the whole transcript jump up and down (flicker).
/// One frame of overlap when the dock first appears is visually harmless.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn swarm_strip_stands_down_for_dock() -> bool {
    let guard = get_or_init_state();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    if swarm_dock_engaged(state) {
        return true;
    }
    state
        .swarm_dock_last_engaged
        .is_some_and(|at| at.elapsed() < SWARM_STRIP_STAND_DOWN_LINGER)
}

/// Forget the per-frame placement/anchor state because the widget render pass
/// was skipped this frame (idle donut takeover, or no widget data at all).
/// Without this, `state.placements` keeps reporting widgets from the last
/// widget-bearing frame: the swarm strip would stand down for a dock that is
/// no longer drawn, leaving the managed agents visible nowhere.
pub(crate) fn note_widget_pass_skipped() {
    let mut guard = get_or_init_state();
    if let Some(state) = guard.as_mut() {
        state.placements.clear();
        state.anchors.clear();
        state.swarm_dock_last_engaged = None;
    }
}

/// Clear the remembered per-frame widget placements (and anchors). Tests that
/// assert on placement-dependent behavior (e.g. the swarm strip standing down
/// while the dock is visible) call this so state from earlier tests in the
/// same process cannot leak into their frame.
#[cfg(test)]
pub(crate) fn clear_widget_placements_for_tests() {
    let mut guard = get_or_init_state();
    if let Some(state) = guard.as_mut() {
        // A prior test's page, settlement or scroll grace must not suppress a
        // fresh fixture. Keep only the explicit enabled preference.
        *state = WidgetsState {
            enabled: state.enabled,
            ..Default::default()
        };
    }
}

/// Legacy API for backwards compatibility - will be removed
/// Calculate the widget layout based on available space
/// Returns the Rect where the widget should be drawn, or None if it shouldn't show
#[deprecated(note = "Use calculate_placements instead")]
pub fn calculate_layout(
    messages_area: Rect,
    free_widths: &[u16],
    data: &InfoWidgetData,
) -> Option<Rect> {
    let margins = Margins {
        right_widths: free_widths.to_vec(),
        left_widths: Vec::new(),
        centered: false,
        ..Default::default()
    };
    let placements = calculate_placements(messages_area, &margins, data);
    placements.first().map(|p| p.rect)
}

pub(super) fn overview_page_index(page_count: usize) -> Option<usize> {
    let mut guard = get_or_init_state();
    let state = guard.as_mut()?;
    let widget_state = state.widget_states.entry(WidgetKind::Overview).or_default();

    if page_count > 1 {
        let now = Instant::now();
        let should_advance = widget_state
            .last_page_switch
            .map(|last| now.duration_since(last).as_secs() >= PAGE_SWITCH_SECONDS)
            .unwrap_or(true);
        if should_advance {
            widget_state.page_index = (widget_state.page_index + 1) % page_count;
            widget_state.last_page_switch = Some(now);
        }
    } else {
        widget_state.page_index = 0;
        widget_state.last_page_switch = None;
    }
    Some(widget_state.page_index.min(page_count - 1))
}

#[cfg(test)]
pub(super) fn reset_placement_fixture() {
    let mut guard = get_or_init_state();
    if let Some(state) = guard.as_mut() {
        state.enabled = true;
        state.placements.clear();
        state.anchors.clear();
        state.widget_states.clear();
    }
}
