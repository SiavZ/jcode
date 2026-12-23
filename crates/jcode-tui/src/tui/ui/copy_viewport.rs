// Purpose: Hold the text, scroll and margins of each pane that can be selected.
// Invariants: Chat, side pane and input each keep one snapshot. A secondary render never clears or replaces them.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

#[derive(Clone)]
pub(super) enum CopyViewportData {
    Dense {
        link_lines: Option<Arc<Vec<Line<'static>>>>,
        wrapped_plain_lines: Arc<Vec<String>>,
        wrapped_copy_offsets: Arc<Vec<usize>>,
        raw_plain_lines: Arc<Vec<String>>,
        wrapped_line_map: Arc<Vec<WrappedLineMap>>,
    },
    ChatFrame {
        prepared: Arc<PreparedChatFrame>,
    },
}

#[derive(Clone)]
pub(super) struct CopyViewportSnapshot {
    pub(super) pane: crate::tui::CopySelectionPane,
    pub(super) data: CopyViewportData,
    pub(super) scroll: usize,
    pub(super) visible_end: usize,
    pub(super) content_area: Rect,
    pub(super) left_margins: Vec<u16>,
}

impl CopyViewportSnapshot {
    pub(super) fn wrapped_plain_line_count(&self) -> usize {
        match &self.data {
            CopyViewportData::Dense {
                wrapped_plain_lines,
                ..
            } => wrapped_plain_lines.len(),
            CopyViewportData::ChatFrame { prepared } => prepared.wrapped_plain_line_count(),
        }
    }

    pub(super) fn wrapped_plain_line(&self, abs_line: usize) -> Option<&str> {
        match &self.data {
            CopyViewportData::Dense {
                wrapped_plain_lines,
                ..
            } => wrapped_plain_lines.get(abs_line).map(String::as_str),
            CopyViewportData::ChatFrame { prepared } => prepared.wrapped_plain_line(abs_line),
        }
    }

    pub(super) fn wrapped_copy_offset(&self, abs_line: usize) -> Option<usize> {
        match &self.data {
            CopyViewportData::Dense {
                wrapped_copy_offsets,
                ..
            } => wrapped_copy_offsets.get(abs_line).copied(),
            CopyViewportData::ChatFrame { prepared } => prepared.wrapped_copy_offset(abs_line),
        }
    }

    pub(super) fn raw_plain_line(&self, raw_line: usize) -> Option<&str> {
        match &self.data {
            CopyViewportData::Dense {
                raw_plain_lines, ..
            } => raw_plain_lines.get(raw_line).map(String::as_str),
            CopyViewportData::ChatFrame { prepared } => prepared.raw_plain_line(raw_line),
        }
    }

    pub(super) fn raw_plain_line_count(&self) -> usize {
        match &self.data {
            CopyViewportData::Dense {
                raw_plain_lines, ..
            } => raw_plain_lines.len(),
            CopyViewportData::ChatFrame { prepared } => prepared.total_raw_lines,
        }
    }

    pub(super) fn wrapped_line_map(&self, abs_line: usize) -> Option<WrappedLineMap> {
        match &self.data {
            CopyViewportData::Dense {
                wrapped_line_map, ..
            } => wrapped_line_map.get(abs_line).copied(),
            CopyViewportData::ChatFrame { prepared } => prepared.wrapped_line_map(abs_line),
        }
    }

    /// If `abs_line` is the label line of a visible inline-image region, return
    /// that image's id. The label line sits exactly one wrapped line above the
    /// region's first placeholder line (see `anchored_image_lines`), so we map a
    /// click on the label row back to the image it annotates.
    pub(super) fn inline_image_id_for_label_line(&self, abs_line: usize) -> Option<u64> {
        let prepared = match &self.data {
            CopyViewportData::ChatFrame { prepared } => prepared,
            CopyViewportData::Dense { .. } => return None,
        };
        prepared
            .image_regions
            .iter()
            .find(|region| {
                region.render == jcode_tui_messages::ImageRegionRender::Fit
                    && region.abs_line_idx == abs_line + 1
            })
            .map(|region| region.hash)
    }
}

#[derive(Clone, Default)]
pub(super) struct CopyViewportSnapshots {
    pub(super) chat: Option<CopyViewportSnapshot>,
    pub(super) side: Option<CopyViewportSnapshot>,
    pub(super) input: Option<CopyViewportSnapshot>,
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_COPY_VIEWPORT: RefCell<CopyViewportSnapshots> = RefCell::new(CopyViewportSnapshots::default());
}

#[cfg(not(test))]
static LAST_COPY_VIEWPORT: OnceLock<Mutex<CopyViewportSnapshots>> = OnceLock::new();

#[cfg(not(test))]
pub(super) fn copy_viewport_state() -> &'static Mutex<CopyViewportSnapshots> {
    LAST_COPY_VIEWPORT.get_or_init(|| Mutex::new(CopyViewportSnapshots::default()))
}

pub(super) fn copy_snapshot_slot_mut(
    snapshots: &mut CopyViewportSnapshots,
    pane: crate::tui::CopySelectionPane,
) -> &mut Option<CopyViewportSnapshot> {
    match pane {
        crate::tui::CopySelectionPane::Chat => &mut snapshots.chat,
        crate::tui::CopySelectionPane::SidePane => &mut snapshots.side,
        crate::tui::CopySelectionPane::Input => &mut snapshots.input,
    }
}

pub(super) fn copy_snapshot_for_pane(
    pane: crate::tui::CopySelectionPane,
) -> Option<CopyViewportSnapshot> {
    #[cfg(test)]
    {
        TEST_COPY_VIEWPORT.with(|snapshots| {
            let snapshots = snapshots.borrow().clone();
            match pane {
                crate::tui::CopySelectionPane::Chat => snapshots.chat,
                crate::tui::CopySelectionPane::SidePane => snapshots.side,
                crate::tui::CopySelectionPane::Input => snapshots.input,
            }
        })
    }
    #[cfg(not(test))]
    {
        let snapshots = copy_viewport_state().lock().ok()?.clone();
        match pane {
            crate::tui::CopySelectionPane::Chat => snapshots.chat,
            crate::tui::CopySelectionPane::SidePane => snapshots.side,
            crate::tui::CopySelectionPane::Input => snapshots.input,
        }
    }
}

pub(crate) fn clear_copy_viewport_snapshot() {
    if secondary_render_active() {
        return;
    }
    #[cfg(test)]
    {
        TEST_COPY_VIEWPORT.with(|state| {
            *state.borrow_mut() = CopyViewportSnapshots::default();
        });
        return;
    }
    #[cfg(not(test))]
    if let Ok(mut state) = copy_viewport_state().lock() {
        *state = CopyViewportSnapshots::default();
    }
}
