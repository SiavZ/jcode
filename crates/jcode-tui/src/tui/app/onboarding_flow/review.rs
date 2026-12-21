// Purpose: Track highlighted actions, selected external logins, telemetry choices and review deadlines.
// Invariants: Pause automatic decisions while choosing logins or editing telemetry and return only approved indices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-base/src/external_auth.rs
// └── crates/jcode-telemetry-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_golden/golden_screens.rs
use std::time::{Duration, Instant};

/// Time before the import summary or legacy continue prompt commits its default.
pub(crate) const DECISION_TIMEOUT: Duration = Duration::from_secs(60);

/// Single-screen review for importing detected external logins.
///
/// On a fresh install we may detect logins left behind by other tools (Codex,
/// Claude Code, Copilot, OpenClaw, Hermes, ...). The default screen is a
/// read-only SUMMARY: it lists everything we detected and lands the user on a
/// preselected "Continue" pill that imports all of it with one Enter. A second
/// "Import less" pill switches to the per-login checkbox list
/// (`choosing = true`) for users who want to opt logins out individually.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImportReview {
    /// All detected importable logins, in display order.
    pub(crate) candidates: Vec<crate::external_auth::ExternalAuthReviewCandidate>,
    /// Per-candidate checked state (parallel to `candidates`). `true` = import.
    /// All start checked so the default action imports everything.
    pub(crate) checked: Vec<bool>,
    /// Index of the row the cursor is currently on (for toggling/highlight).
    pub(crate) cursor: usize,
    /// Focus flag for the "Continue" pill.
    ///
    /// On the summary screen (`choosing == false`) this is `true` when the
    /// "Continue" pill is focused (the default landing spot) and `false` when
    /// the "Import less" pill is focused.
    ///
    /// On the checkbox list (`choosing == true`) it is `true` while the
    /// "Continue" pill above/below the rows is focused rather than a login row.
    pub(crate) continue_focused: bool,
    /// `false` = the default summary screen (detected logins listed read-only,
    /// Continue preselected). `true` = the per-login checkbox list.
    pub(crate) choosing: bool,
    /// When the screen was first shown, for the single decision countdown.
    pub(crate) shown_at: Instant,
}

impl ImportReview {
    /// Create a review for the given candidates with every login pre-checked,
    /// starting on the summary screen with Import preselected.
    /// Returns `None` if there are no candidates.
    pub(crate) fn new(
        candidates: Vec<crate::external_auth::ExternalAuthReviewCandidate>,
    ) -> Option<Self> {
        if candidates.is_empty() {
            return None;
        }
        let checked = vec![true; candidates.len()];
        Some(Self {
            candidates,
            checked,
            cursor: 0,
            continue_focused: true,
            choosing: false,
            shown_at: Instant::now(),
        })
    }

    /// Switch from the summary screen to the per-login checkbox list, with the
    /// cursor on the first login row.
    pub(crate) fn enter_choose_mode(&mut self) {
        self.choosing = true;
        self.continue_focused = false;
        self.cursor = 0;
    }

    /// The candidate the cursor is currently on, if any. Returns `None` while
    /// the "Continue" pill is focused.
    #[allow(dead_code)] // Accessor kept for the import-review UI; not wired to a caller yet.
    pub(crate) fn current(&self) -> Option<&crate::external_auth::ExternalAuthReviewCandidate> {
        if self.continue_focused {
            return None;
        }
        self.candidates.get(self.cursor)
    }

    /// 1-based position of the cursor row (for "1 of 3" display).
    #[allow(dead_code)] // Accessor kept for the import-review UI; not wired to a caller yet.
    pub(crate) fn position(&self) -> usize {
        self.cursor + 1
    }

    /// Total number of candidates being reviewed.
    pub(crate) fn total(&self) -> usize {
        self.candidates.len()
    }

    /// Move focus to the previous item, treating the "Continue" pill as a single
    /// element that sits both above and below the list. The cycle is:
    /// Continue -> last row -> ... -> first row -> Continue.
    pub(crate) fn cursor_up(&mut self) {
        if self.candidates.is_empty() {
            return;
        }
        if self.continue_focused {
            // From Continue, step up onto the last row.
            self.continue_focused = false;
            self.cursor = self.candidates.len() - 1;
        } else if self.cursor == 0 {
            // Above the first row sits the Continue pill.
            self.continue_focused = true;
        } else {
            self.cursor -= 1;
        }
    }

    /// Move focus to the next item. The cycle is:
    /// first row -> ... -> last row -> Continue -> first row.
    pub(crate) fn cursor_down(&mut self) {
        if self.candidates.is_empty() {
            return;
        }
        if self.continue_focused {
            // From Continue, step down onto the first row.
            self.continue_focused = false;
            self.cursor = 0;
        } else if self.cursor + 1 >= self.candidates.len() {
            // Below the last row sits the Continue pill.
            self.continue_focused = true;
        } else {
            self.cursor += 1;
        }
    }

    /// Toggle the checked state of the row under the cursor. No-op while the
    /// "Continue" pill is focused.
    pub(crate) fn toggle_current(&mut self) {
        if self.continue_focused {
            return;
        }
        if let Some(slot) = self.checked.get_mut(self.cursor) {
            *slot = !*slot;
        }
    }

    /// Set the checked state of the row under the cursor. No-op while the
    /// "Continue" pill is focused.
    pub(crate) fn set_current(&mut self, checked: bool) {
        if self.continue_focused {
            return;
        }
        if let Some(slot) = self.checked.get_mut(self.cursor) {
            *slot = checked;
        }
    }

    /// Whether the row under the cursor is currently checked. False while the
    /// "Continue" pill is focused.
    #[allow(dead_code)] // Accessor kept for the import-review UI; not wired to a caller yet.
    pub(crate) fn current_checked(&self) -> bool {
        if self.continue_focused {
            return false;
        }
        self.checked.get(self.cursor).copied().unwrap_or(false)
    }

    /// The zero-based indices of all checked (to-be-imported) candidates.
    pub(crate) fn approved_indices(&self) -> Vec<usize> {
        self.checked
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| c.then_some(i))
            .collect()
    }

    /// How many logins are currently checked for import.
    pub(crate) fn checked_count(&self) -> usize {
        self.checked.iter().filter(|&&c| c).count()
    }

    /// Seconds left before the screen auto-commits its default (import all
    /// currently-checked logins).
    pub(crate) fn seconds_remaining(&self) -> u64 {
        DECISION_TIMEOUT
            .saturating_sub(self.shown_at.elapsed())
            .as_secs()
    }

    /// Never auto-commit while the user is choosing individual logins.
    pub(crate) fn timed_out(&self) -> bool {
        !self.choosing && self.shown_at.elapsed() >= DECISION_TIMEOUT
    }
}
