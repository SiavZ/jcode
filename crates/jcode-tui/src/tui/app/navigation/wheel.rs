// Purpose: Accumulate bounded scroll intent and drain steps against the selected viewport.
// Invariants: Limit acceleration and discard unproductive motion at a scroll boundary.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// └── crates/jcode-tui/src/tui/session_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/handterm_native_scroll.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/reasoning_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_notches.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
use super::*;

impl App {
    pub(super) const MOUSE_SCROLL_INTENT_LINES: i16 = 3;
    /// Upper bound on lines enqueued per wheel notch after velocity
    /// acceleration. Kept close to the base intent so the boost is only a subtle
    /// nudge on fast flicks rather than a large jump.
    const MOUSE_SCROLL_MAX_INTENT_LINES: i16 = 5;
    /// Maximum accumulated scroll momentum. Slightly above the original so a fast
    /// flick still glides a touch, without long runaway momentum.
    const MOUSE_SCROLL_MAX_QUEUE: i16 = 30;

    pub(in crate::tui::app) fn enqueue_mouse_scroll(
        &mut self,
        target: MouseScrollTarget,
        direction: i16,
    ) {
        if direction == 0 {
            return;
        }

        let trace_scroll = tui_mouse_scroll_trace_enabled();
        let before_queue = self.mouse_scroll_queue;
        let before_target = self.mouse_scroll_target;
        if self.mouse_scroll_target != Some(target) {
            self.mouse_scroll_target = Some(target);
            self.mouse_scroll_queue = 0;
        }

        // Velocity-based acceleration: infer how hard the wheel was flicked from
        // the gap since the previous wheel event (the terminal does not report a
        // physical force). Rapid consecutive notches (a fast flick) advance more
        // lines per notch; deliberate single notches stay at the base intent so
        // fine positioning is still precise. Shared by the chat viewport and the
        // /resume preview since both enqueue here.
        let now = Instant::now();
        let multiplier = self
            .last_mouse_scroll
            .map(|last| Self::scroll_acceleration_multiplier(now.saturating_duration_since(last)))
            .unwrap_or(1);
        self.last_mouse_scroll = Some(now);
        let intent = Self::scroll_intent_lines(multiplier);
        let delta = direction * intent;
        self.mouse_scroll_queue = self
            .mouse_scroll_queue
            .saturating_add(delta)
            .clamp(-Self::MOUSE_SCROLL_MAX_QUEUE, Self::MOUSE_SCROLL_MAX_QUEUE);
        if trace_scroll {
            crate::logging::event_info(
                "TUI_MOUSE_SCROLL_QUEUE",
                [
                    ("target", format!("{:?}", target)),
                    ("direction", direction.to_string()),
                    ("delta", delta.to_string()),
                    ("multiplier", multiplier.to_string()),
                    ("before_queue", before_queue.to_string()),
                    ("before_target", format!("{:?}", before_target)),
                    ("after_queue", self.mouse_scroll_queue.to_string()),
                    ("after_target", format!("{:?}", self.mouse_scroll_target)),
                ],
            );
        }
        self.drain_mouse_scroll_animation(Self::MOUSE_SCROLL_INTENT_LINES as usize);
    }

    /// Queue an exact row delta supplied by a native terminal integration.
    ///
    /// Unlike a terminal mouse notch, the native host has already converted its
    /// pixel gesture into rows, so applying the regular three-line intent would
    /// amplify the gesture. Commit one row immediately for responsive feedback
    /// and let subsequent redraw ticks reveal the remaining intermediate rows.
    pub(in crate::tui::app) fn enqueue_native_scroll(
        &mut self,
        target: MouseScrollTarget,
        delta: i32,
    ) {
        if delta == 0 {
            return;
        }

        if self.mouse_scroll_target != Some(target) {
            self.mouse_scroll_target = Some(target);
            self.mouse_scroll_queue = 0;
        }

        let delta = delta.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        self.mouse_scroll_queue = self
            .mouse_scroll_queue
            .saturating_add(delta)
            .clamp(-Self::MOUSE_SCROLL_MAX_QUEUE, Self::MOUSE_SCROLL_MAX_QUEUE);
        self.drain_mouse_scroll_animation(1);
    }

    /// Map the gap between consecutive wheel events to an intent multiplier. A
    /// shorter gap means a faster flick (more "force"), so the wheel covers a
    /// little more ground. The boost is intentionally subtle: at most a modest
    /// bump on rapid flicks, with deliberate notches staying at 1x for precise
    /// positioning.
    pub(in crate::tui::app) fn scroll_acceleration_multiplier(gap: std::time::Duration) -> i16 {
        let ms = gap.as_millis();
        if ms <= 30 { 2 } else { 1 }
    }

    /// Lines enqueued per wheel notch for a given velocity multiplier, capped so
    /// even the hardest flick stays controllable.
    pub(in crate::tui::app) fn scroll_intent_lines(multiplier: i16) -> i16 {
        (Self::MOUSE_SCROLL_INTENT_LINES * multiplier).min(Self::MOUSE_SCROLL_MAX_INTENT_LINES)
    }

    pub(in crate::tui::app) fn mouse_scroll_drain_amount(&self) -> usize {
        // Gentle ease-out: drain a few lines per frame for a fresh flick,
        // decelerating to one line as the queue empties. Kept close to the
        // original feel so momentum does not glide far.
        let queued = self.mouse_scroll_queue.unsigned_abs() as usize;

        if queued >= 6 {
            3
        } else if queued >= 3 {
            2
        } else {
            1
        }
    }

    fn drain_mouse_scroll_animation(&mut self, max_steps: usize) {
        let Some(target) = self.mouse_scroll_target else {
            self.mouse_scroll_queue = 0;
            return;
        };
        if self.mouse_scroll_queue == 0 || max_steps == 0 {
            if self.mouse_scroll_queue == 0 {
                self.mouse_scroll_target = None;
            }
            return;
        }

        let direction = self.mouse_scroll_queue.signum();
        let steps = max_steps.min(self.mouse_scroll_queue.unsigned_abs() as usize);
        let before_queue = self.mouse_scroll_queue;
        let before = tui_mouse_scroll_trace_enabled().then(|| MouseScrollTraceState::capture(self));

        for _ in 0..steps {
            if !self.apply_mouse_scroll_step(target, direction) {
                self.mouse_scroll_queue = 0;
                self.mouse_scroll_target = None;
                if let Some(before) = before.as_ref() {
                    crate::logging::event_info(
                        "TUI_MOUSE_SCROLL_DRAIN",
                        [
                            ("target", format!("{:?}", target)),
                            ("direction", direction.to_string()),
                            ("steps", steps.to_string()),
                            ("before_queue", before_queue.to_string()),
                            ("after_queue", self.mouse_scroll_queue.to_string()),
                            ("stopped_early", "true".to_string()),
                            ("before", before.summary()),
                            ("after", MouseScrollTraceState::capture(self).summary()),
                        ],
                    );
                }
                return;
            }
        }

        self.mouse_scroll_queue -= direction * steps as i16;
        if self.mouse_scroll_queue == 0 {
            self.mouse_scroll_target = None;
        }
        if let Some(before) = before.as_ref() {
            crate::logging::event_info(
                "TUI_MOUSE_SCROLL_DRAIN",
                [
                    ("target", format!("{:?}", target)),
                    ("direction", direction.to_string()),
                    ("steps", steps.to_string()),
                    ("before_queue", before_queue.to_string()),
                    ("after_queue", self.mouse_scroll_queue.to_string()),
                    ("stopped_early", "false".to_string()),
                    ("before", before.summary()),
                    ("after", MouseScrollTraceState::capture(self).summary()),
                ],
            );
        }
    }

    pub(in crate::tui::app) fn apply_mouse_scroll_step(
        &mut self,
        target: MouseScrollTarget,
        direction: i16,
    ) -> bool {
        match target {
            MouseScrollTarget::Chat => {
                if direction < 0 {
                    self.scroll_up(1)
                } else {
                    self.scroll_down(1)
                }
            }
            MouseScrollTarget::SidePane => {
                self.side_pane_scroll_by(if direction < 0 { -1 } else { 1 })
            }
            MouseScrollTarget::HelpOverlay => {
                let Some(current) = self.help_scroll else {
                    return false;
                };
                let current = crate::tui::ui::clamp_overlay_scroll(current);
                self.help_scroll = Some(if direction < 0 {
                    current.saturating_sub(1)
                } else {
                    current.saturating_add(1)
                });
                true
            }
            MouseScrollTarget::ChangelogOverlay => {
                let Some(current) = self.changelog_scroll else {
                    return false;
                };
                let current = crate::tui::ui::clamp_overlay_scroll(current);
                self.changelog_scroll = Some(if direction < 0 {
                    current.saturating_sub(1)
                } else {
                    current.saturating_add(1)
                });
                true
            }
            MouseScrollTarget::CommitLogOverlay => self.scroll_commit_log_overlay(direction),
            MouseScrollTarget::ModelStatusOverlay => {
                let Some(current) = self.model_status_scroll else {
                    return false;
                };
                let current = crate::tui::ui::clamp_overlay_scroll(current);
                self.model_status_scroll = Some(if direction < 0 {
                    current.saturating_sub(1)
                } else {
                    current.saturating_add(1)
                });
                true
            }
            MouseScrollTarget::SessionPickerPreview => {
                let Some(picker_cell) = self.session_picker_overlay.as_ref() else {
                    return false;
                };
                picker_cell
                    .borrow_mut()
                    .apply_preview_scroll_step(direction)
            }
        }
    }

    pub(in crate::tui::app) fn progress_mouse_scroll_animation(&mut self) {
        self.drain_mouse_scroll_animation(self.mouse_scroll_drain_amount());
    }
}
