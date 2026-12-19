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

/// How long we wait on a yes/no decision phase (login import, telemetry
/// consent) before auto-selecting the highlighted default. We keep this short
/// enough that the user doesn't get stuck deliberating, but long enough to
/// read the prompt.
pub(crate) const DECISION_TIMEOUT: Duration = Duration::from_secs(60);
/// State of the "Telemetry settings" page: a "Continue" button on top
/// (focused by default) followed by one checkbox per telemetry category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TelemetrySettings {
    /// 0 = the Continue button, 1.. = category rows in
    /// [`crate::telemetry::TelemetryCategory::ALL`] order.
    pub(crate) cursor: usize,
    pub(crate) checked: [bool; 6],
}

impl TelemetrySettings {
    pub(crate) const ROWS: usize = 1 + 6;

    /// Open with the persisted choices, Continue focused.
    pub(crate) fn current() -> Self {
        Self {
            cursor: 0,
            checked: crate::telemetry::category_settings(),
        }
    }

    pub(crate) fn step(&mut self, forward: bool) {
        self.cursor = if forward {
            (self.cursor + 1) % Self::ROWS
        } else {
            (self.cursor + Self::ROWS - 1) % Self::ROWS
        };
    }

    /// Toggle the focused checkbox. Returns false on the Continue row.
    pub(crate) fn toggle(&mut self) -> bool {
        match self.cursor.checked_sub(1) {
            Some(i) => {
                self.checked[i] = !self.checked[i];
                true
            }
            None => false,
        }
    }

    pub(crate) fn set_all(&mut self, on: bool) {
        self.checked = [on; 6];
    }

    pub(crate) fn persist(&self) {
        crate::telemetry::set_category_settings(self.checked);
    }

    pub(crate) fn status_label(&self) -> String {
        status_label_for(self.checked)
    }
}

/// Short status-line summary of a set of category choices.
pub(crate) fn status_label_for(checked: [bool; 6]) -> String {
    let on = checked.iter().filter(|c| **c).count();
    if on == 0 {
        "Telemetry: off".to_string()
    } else if on == checked.len() {
        "Telemetry: sharing everything, thank you".to_string()
    } else {
        format!("Telemetry: {on} of {} categories on", checked.len())
    }
}

/// Single-screen review for importing detected external logins.
///
/// On a fresh install we may detect logins left behind by other tools (Codex,
/// Claude Code, Copilot, OpenClaw, Hermes, ...). The default screen is a
/// read-only SUMMARY: it lists everything we detected and lands the user on a
/// preselected "Continue" pill that imports all of it with one Enter. A second
/// "Choose what to import" pill switches to the per-login checkbox list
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
    /// the "Choose what to import" pill is focused.
    ///
    /// On the checkbox list (`choosing == true`) it is `true` while the
    /// "Continue" pill above/below the rows is focused rather than a login row.
    pub(crate) continue_focused: bool,
    /// `false` = the default summary screen (detected logins listed read-only,
    /// Continue preselected). `true` = the per-login checkbox list.
    pub(crate) choosing: bool,
    /// Which summary pill is focused when `choosing == false`.
    pub(crate) summary_pill: SummaryPill,
    /// `Some` while the "Telemetry settings" sub-page is open, holding the
    /// highlighted level. Committing or pressing Esc returns to the summary.
    pub(crate) telemetry: Option<TelemetrySettings>,
    /// When the screen was first shown, for the single decision countdown.
    pub(crate) shown_at: Instant,
}

/// The actions on the import summary screen, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SummaryPill {
    /// Import every detected login and move on (default).
    Continue,
    /// Open the per-login checkbox list to import fewer logins.
    ImportLess,
    /// Open the telemetry settings sub-page.
    Telemetry,
}

impl SummaryPill {
    const ORDER: [SummaryPill; 3] = [
        SummaryPill::Continue,
        SummaryPill::ImportLess,
        SummaryPill::Telemetry,
    ];

    fn index(self) -> usize {
        Self::ORDER.iter().position(|&p| p == self).unwrap_or(0)
    }

    fn step(self, forward: bool) -> Self {
        let len = Self::ORDER.len();
        let i = self.index();
        let next = if forward {
            (i + 1) % len
        } else {
            (i + len - 1) % len
        };
        Self::ORDER[next]
    }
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
            summary_pill: SummaryPill::Continue,
            telemetry: None,
            shown_at: Instant::now(),
        })
    }

    /// Switch from the summary screen to the per-login checkbox list, with the
    /// cursor on the first login row.
    pub(crate) fn enter_choose_mode(&mut self) {
        self.choosing = true;
        self.continue_focused = false;
        self.cursor = 0;
        self.telemetry = None;
    }

    /// Open the telemetry settings sub-page with the persisted choices and
    /// the Continue button focused.
    pub(crate) fn open_telemetry(&mut self) {
        self.telemetry = Some(TelemetrySettings::current());
    }

    /// Give the user a fresh review period after either Save or Esc.
    pub(crate) fn close_telemetry(&mut self) {
        self.telemetry = None;
        self.shown_at = Instant::now();
    }

    /// Move the summary pill focus. Keeps `continue_focused` in sync so the
    /// existing rendering/commit paths stay correct.
    pub(crate) fn summary_step(&mut self, forward: bool) {
        self.summary_pill = self.summary_pill.step(forward);
        self.continue_focused = self.summary_pill == SummaryPill::Continue;
    }

    /// Focus a specific summary pill (used by tests to land directly on a
    /// given screen state).
    #[cfg(test)]
    pub(crate) fn focus_summary_pill(&mut self, pill: SummaryPill) {
        self.summary_pill = pill;
        self.continue_focused = pill == SummaryPill::Continue;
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

    /// Whether the decision countdown has elapsed. Paused while the telemetry
    /// settings sub-page or the per-login "Import less" list is open, so the
    /// screen never commits the import out from under a user who is choosing.
    pub(crate) fn timed_out(&self) -> bool {
        self.telemetry.is_none() && !self.choosing && self.shown_at.elapsed() >= DECISION_TIMEOUT
    }
}
