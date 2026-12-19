// Purpose: Track held results, busy chrome, publication cadence and automatic focus for each query.
// Invariants: Do not extend focus on a repeated query and flush pending changes when search ends.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// └── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
#[derive(Default)]
pub(in super::super) struct SearchSelection {
    query: String,
    follow_until: Option<std::time::Instant>,
    last_publish: Option<std::time::Instant>,
    unpublished_results: bool,
    /// Rows shown before the query changed, in display order. They stay on
    /// screen until the worker reports for the new query, so typing never
    /// blanks or reshuffles the list between keystrokes.
    pub(super) held: Option<Vec<String>>,
    /// When the current query started, for delaying busy chrome.
    query_changed_at: Option<std::time::Instant>,
}

/// Searches that finish sooner than this never show busy chrome, so the help
/// line and border do not blink on every keystroke.
const BUSY_CHROME_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

impl SearchSelection {
    /// `shown` lists the rows currently on screen, read only on a change.
    pub(super) fn update_query(&mut self, query: &str, shown: impl FnOnce() -> Vec<String>) {
        let query = query.trim().to_lowercase();
        if self.query != query {
            if query.is_empty() {
                self.held = None;
            } else if self.held.is_none() {
                self.held = Some(shown());
            }
            self.query_changed_at = Some(std::time::Instant::now());
            self.follow_until = (!query.is_empty())
                .then(|| std::time::Instant::now() + std::time::Duration::from_secs(1));
            self.query = query;
            self.last_publish = Some(std::time::Instant::now());
            self.unpublished_results = false;
        }
    }

    pub(in super::super) fn following(&self) -> bool {
        self.follow_until
            .is_some_and(|until| std::time::Instant::now() < until)
    }

    pub(in super::super) fn stop(&mut self) {
        self.follow_until = None;
    }

    /// The list still shows the previous query's rows.
    pub(in super::super) fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// Auto-focus was not overridden by manual navigation for this query.
    pub(super) fn wants_focus(&self) -> bool {
        self.follow_until.is_some()
    }

    /// Whether a still-running search has lasted long enough to say so.
    pub(in super::super) fn busy_visible(&self) -> bool {
        self.query_changed_at
            .is_none_or(|at| at.elapsed() >= BUSY_CHROME_DELAY)
    }

    #[cfg(test)]
    pub(in super::super) fn show_busy_for_test(&mut self) {
        self.query_changed_at = None;
    }

    /// Coalesce worker batches into at most eight list/preview updates per
    /// second. Completion always flushes, including a channel disconnect with
    /// no new results in that poll.
    pub(super) fn publish_results(&mut self, changed: bool, pending: bool) -> bool {
        self.unpublished_results |= changed;
        let ready = !pending
            || self
                .last_publish
                .is_none_or(|last| last.elapsed() >= std::time::Duration::from_millis(125));
        if self.unpublished_results && ready {
            self.unpublished_results = false;
            self.last_publish = Some(std::time::Instant::now());
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(in super::super) fn publish_next_poll_for_test(&mut self) {
        self.last_publish = None;
    }

    #[cfg(test)]
    pub(in super::super) fn expire_for_test(&mut self) {
        self.follow_until = Some(std::time::Instant::now());
    }
}

#[cfg(test)]
mod search_selection_tests {
    use super::*;

    #[test]
    fn progressive_batches_wait_for_publish_interval_but_completion_flushes() {
        let mut selection = SearchSelection::default();
        selection.update_query("needle", Vec::new);
        assert!(!selection.publish_results(true, true));
        assert!(!selection.publish_results(true, true));
        selection.last_publish =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(126));
        assert!(selection.publish_results(false, true));
        assert!(!selection.publish_results(false, true));
        assert!(!selection.publish_results(true, true));
        assert!(selection.publish_results(false, false));
        assert!(!selection.publish_results(false, false));
    }

    #[test]
    fn changing_query_discards_unpublished_results() {
        let mut selection = SearchSelection::default();
        selection.update_query("old", Vec::new);
        assert!(!selection.publish_results(true, true));
        selection.update_query("new", Vec::new);
        assert!(!selection.publish_results(false, false));
    }

    #[test]
    fn follows_for_one_second_without_extending_on_rebuild() {
        let mut selection = SearchSelection::default();
        selection.update_query("needle", Vec::new);
        assert!(selection.following());
        let deadline = selection.follow_until.unwrap();
        selection.update_query("needle", Vec::new);
        assert_eq!(selection.follow_until, Some(deadline));
        selection.follow_until = Some(std::time::Instant::now());
        assert!(!selection.following());
        selection.update_query("needle", Vec::new);
        assert!(
            !selection.following(),
            "same query must not restart an expired window"
        );
        selection.update_query("another query", Vec::new);
        assert!(selection.following());
        selection.stop();
        selection.update_query("another query", Vec::new);
        assert!(
            !selection.following(),
            "refresh must not undo a manual override"
        );
        selection.update_query("", Vec::new);
        assert!(!selection.following());
    }
}
