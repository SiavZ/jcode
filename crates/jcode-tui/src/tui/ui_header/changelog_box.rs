// Purpose: Draw the box of unseen release notes above the header.
// Invariants: Borrow the cached entries and return no rows if the box does not fit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/changelog_box.rs
// ├── crates/jcode-tui/src/tui/ui_changelog.rs
// └── crates/jcode-tui/src/tui/ui_header_helpers_01.rs
use super::updates_box_lines_from_entries;
use crate::tui::ui::changelog::get_unseen_changelog_entries;
use ratatui::prelude::*;
#[cfg(test)]
use std::sync::OnceLock;

#[cfg(test)]
pub(super) fn unseen_changelog_entries_override() -> &'static std::sync::Mutex<Option<Vec<String>>>
{
    static OVERRIDE: OnceLock<std::sync::Mutex<Option<Vec<String>>>> = OnceLock::new();
    OVERRIDE.get_or_init(|| std::sync::Mutex::new(None))
}

// Borrow the cached entries only while building owned output. Do not introduce a
// header-side cache: the changelog getter remains responsible for invalidation.
pub(super) fn with_unseen_changelog_entries<R>(render: impl FnOnce(&[String]) -> R) -> R {
    #[cfg(test)]
    {
        if let Ok(guard) = unseen_changelog_entries_override().lock()
            && let Some(entries) = guard.as_ref()
        {
            return render(entries);
        }
    }
    render(get_unseen_changelog_entries())
}

// Existing override lifecycle tests request an owned snapshot. Production
// rendering uses the borrowed callback and never takes this test-only copy.
#[cfg(test)]
pub(super) fn unseen_changelog_entries() -> Vec<String> {
    with_unseen_changelog_entries(<[String]>::to_vec)
}

#[cfg(test)]
pub(crate) fn set_unseen_changelog_entries_override_for_tests(entries: Option<Vec<String>>) {
    let mut guard = unseen_changelog_entries_override()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = entries;
}

/// Keep an override in place only while its owning render test is in scope.
/// Callers must hold the shared render-state test lock before creating this guard.
#[cfg(test)]
pub(crate) struct ChangelogEntriesOverrideGuard;

#[cfg(test)]
pub(crate) fn scoped_unseen_changelog_entries_override_for_tests(
    entries: Vec<String>,
) -> ChangelogEntriesOverrideGuard {
    set_unseen_changelog_entries_override_for_tests(Some(entries));
    ChangelogEntriesOverrideGuard
}

#[cfg(test)]
impl Drop for ChangelogEntriesOverrideGuard {
    fn drop(&mut self) {
        set_unseen_changelog_entries_override_for_tests(None);
    }
}

/// Build the "Updates" rounded box (unseen release notes) so it can be
/// rendered inside the top padding above the header. `max_lines` bounds the
/// total height including the box borders; entries beyond the budget are
/// collapsed into a "…N more" line. Returns an empty vec when there are no
/// unseen entries or the budget/width is too small for a box.
pub(in crate::tui::ui) fn build_updates_box_lines(
    width: u16,
    max_lines: usize,
) -> Vec<Line<'static>> {
    let w = width as usize;
    if w <= 20 || max_lines < 3 {
        return Vec::new();
    }
    with_unseen_changelog_entries(|entries| updates_box_lines_from_entries(w, max_lines, entries))
}
