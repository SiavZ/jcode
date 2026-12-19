// Purpose: Present full frames, spinner cells and idle animation updates while retaining the last drawn state.
// Invariants: Require a matching composer and valid retained area for partial updates and reseed after buffer swaps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-logging/src/watchdog.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_animation_repaint.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/retention_tests.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/network.rs
// └── crates/jcode-tui/src/tui/app/turn/stream_input.rs
use super::*;
use crossterm::cursor::{RestorePosition, SavePosition};
use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use std::io::Write;
/// State the animation-only fast path consults before it may run, snapshotted
/// so the decision itself is a pure function (see
/// [`idle_animation_fast_path_blocked_reason`]).
struct IdleAnimationFastPathInputs {
    has_previous_frame: bool,
    animation_active: bool,
    has_animation_area: bool,
    force_full_redraw: bool,
    force_full_repaint: bool,
    composer_changed: bool,
    command_palette_visible: bool,
}

/// Why the animation-only partial repaint must not run, or `None` when it may.
///
/// Pure so the precedence and each individual guard are directly testable;
/// `idle_animation_only_available` feeds it live state and reports the reason
/// to `draw-stats`.
fn idle_animation_fast_path_blocked_reason(
    inputs: &IdleAnimationFastPathInputs,
) -> Option<&'static str> {
    if !inputs.has_previous_frame {
        Some("no_previous_frame")
    } else if !inputs.animation_active {
        Some("animation_inactive")
    } else if !inputs.has_animation_area {
        Some("no_animation_area")
    } else if inputs.force_full_redraw {
        Some("force_full_redraw")
    } else if inputs.force_full_repaint {
        Some("force_full_repaint")
    } else if inputs.composer_changed {
        // The user typed (or edited) since the last full frame. This path
        // reuses that frame outside the animation rows, so it physically
        // cannot show the new input line; taking it would consume the redraw
        // the keystroke requested and defer the glyph to a later full frame.
        Some("input_changed")
    } else if inputs.command_palette_visible {
        // The command palette floats over the rows directly below the
        // composer, which on a fresh idle screen are the animation rows.
        // This path resets and redraws exactly those rows, so it would erase
        // the palette milliseconds after every chrome full frame painted it:
        // pressing `/` in a fresh session made the menu blink in and out at
        // the chrome full-frame cadence. Stand down until the palette closes.
        Some("command_palette_visible")
    } else {
        None
    }
}

#[derive(Default)]
pub(in crate::tui::app) struct StatusSpinnerRenderer {
    last_frame: Option<Buffer>,
    last_theme: jcode_tui_style::ThemeMode,
    pub(super) last_full_frame_at: Option<Instant>,
    /// Animated rectangle whose surrounding cells are currently seeded into
    /// ratatui's working buffer.
    ///
    /// The animation-only repaint used to `clone_from` the whole previous frame
    /// every tick just to re-render one rectangle over it: ~920k cell copies a
    /// second at 60fps on a 160x48 terminal, to update ~2200 cells. Once the
    /// working buffer has been seeded for a given rectangle, everything outside it
    /// is already correct (this path is the only writer between full frames), so
    /// later work can copy just those rows while that seed remains live. Cleared
    /// by [`Self::invalidate`] and after every buffer swap, because ratatui resets
    /// the next working buffer as part of the swap.
    seeded_animation_area: Option<Rect>,
    /// Composer contents as of the last full frame.
    ///
    /// The animation-only path reuses that frame for everything except the
    /// decorative rows, so it cannot show a newer input line. Without this it
    /// would "satisfy" the redraw a keystroke asked for while omitting the
    /// character, which then waited for a later full frame. Measured against a
    /// live client: typing echoed to the terminal in ~7ms but only reached the
    /// screen ~500ms later; with the guard the same keystroke paints in ~6ms.
    last_full_frame_input: String,
}

impl StatusSpinnerRenderer {
    pub(in crate::tui::app) fn spinner_only_available(&self, app: &App) -> bool {
        status_spinner_only_symbol(app).is_some()
    }

    pub(in crate::tui::app) fn invalidate(&mut self) {
        self.last_frame = None;
        self.last_full_frame_at = None;
        // Nothing is known to be seeded any more, so the next animation-only
        // repaint must do one full seed before it may copy just the animated
        // rows again.
        self.seeded_animation_area = None;
        self.last_full_frame_input.clear();
    }

    /// Remember only the cells a partial repaint changed, before ratatui resets
    /// its working buffer. The snapshot must match the flushed frame exactly.
    fn remember_partial_frame(&mut self, rendered: &Buffer, area: Rect) {
        if let Some(last) = self.last_frame.as_mut() {
            copy_cells_in(rendered, last, area);
        }
    }

    /// Present an animation frame and forget its working-buffer seed.
    ///
    /// `Terminal::swap_buffers` resets the buffer that the next tick will draw
    /// into, so cells outside the animation area are no longer seeded there.
    fn swap_after_animation_frame<B: ratatui::backend::Backend>(
        &mut self,
        terminal: &mut ratatui::Terminal<B>,
    ) {
        terminal.swap_buffers();
        self.seeded_animation_area = None;
    }

    /// Whether the decorative idle-animation rows can be repainted on their own,
    /// reusing the rest of the previous frame.
    ///
    /// Available only when the previous full frame actually drew the animation
    /// and nothing else in the app needs a repaint this tick. On an idle screen
    /// the animation is the sole moving element, so a full render at animation
    /// FPS re-derives the transcript, header, status, and composer into
    /// byte-identical cells. That was measured at a ~50ms median per tick on an
    /// 8-core laptop, which is what made the animation visibly lag.
    /// Whether the composer differs from what the last full frame drew.
    ///
    /// The animation-only repaint reuses that frame everywhere except the
    /// decorative rows, so it cannot display a newer input line.
    fn composer_changed_since_last_full_frame(&self, input: &str) -> bool {
        input != self.last_full_frame_input
    }

    pub(in crate::tui::app) fn idle_animation_only_available(&self, app: &App) -> bool {
        if self.last_theme != jcode_tui_style::theme_mode() {
            return false;
        }
        let blocked = idle_animation_fast_path_blocked_reason(&IdleAnimationFastPathInputs {
            has_previous_frame: self.last_frame.is_some(),
            animation_active: crate::tui::idle_donut_active(app),
            has_animation_area: crate::tui::ui::last_idle_animation_area().is_some(),
            force_full_redraw: app.force_full_redraw,
            force_full_repaint: app.force_full_repaint,
            composer_changed: self.composer_changed_since_last_full_frame(&app.input),
            command_palette_visible: slash_command_palette_may_be_visible(&app.input, || {
                !app.command_suggestions().is_empty()
            }),
        });
        if let Some(reason) = blocked {
            crate::tui::ui::note_idle_animation_fast_path_blocked(reason);
            return false;
        }

        let allowed = idle_animation_partial_repaint_allowed(
            crate::tui::periodic_redraw_required_excluding_idle_animation(app),
            self.last_full_frame_at.map(|at| at.elapsed()),
        );
        if !allowed {
            crate::tui::ui::note_idle_animation_fast_path_blocked("chrome_full_frame_due");
        }
        allowed
    }

    /// Repaint just the idle-animation rows over the previous frame.
    ///
    /// Returns `false` when the fast path cannot be used, in which case the
    /// caller must fall back to a full redraw.
    ///
    /// "Cheap" here is relative to a full render, but this used to be far more
    /// expensive than it needed to be: it cloned the entire screen buffer twice
    /// per frame (`clone_from` to seed the working buffer, then `clone` to keep a
    /// copy) even though only `area` changes. At 60fps on a 160x48 terminal that
    /// is ~920k cell copies a second to update ~2200 cells. Measured on a real
    /// session, the animation cost 0.257 CPU cores over an idle client and nearly
    /// doubled keystroke latency (p50 6.6ms vs 3.5ms). Now only the animated rows
    /// are touched, in both buffers.
    pub(in crate::tui::app) fn draw_idle_animation_only(
        &mut self,
        app: &App,
        terminal: &mut DefaultTerminal,
    ) -> Result<bool> {
        if self.last_theme != jcode_tui_style::theme_mode() {
            return Ok(false);
        }
        let Some(previous_frame) = self.last_frame.as_ref() else {
            return Ok(false);
        };
        let Some(area) = crate::tui::ui::last_idle_animation_area() else {
            return Ok(false);
        };
        // The terminal may have been resized since that frame was captured.
        if !previous_frame.area.contains((area.x, area.y).into())
            || area.right() > previous_frame.area.right()
            || area.bottom() > previous_frame.area.bottom()
        {
            return Ok(false);
        }

        {
            let current_buffer = terminal.current_buffer_mut();
            if current_buffer.area != previous_frame.area {
                return Ok(false);
            }
            // Seed the working buffer from the last known frame. Only the
            // animated rows can differ once this path owns the screen (it is the
            // only writer between full frames), so a live seed can reuse just
            // those rows. `swap_buffers` resets the next working buffer, and the
            // presentation hook below invalidates the seed at that boundary.
            if self.seeded_animation_area == Some(area) {
                copy_cells_in(previous_frame, current_buffer, area);
            } else {
                current_buffer.area = previous_frame.area;
                current_buffer.content.clone_from(&previous_frame.content);
                self.seeded_animation_area = Some(area);
            }
            crate::tui::ui::render_idle_animation_into(
                current_buffer,
                area,
                crate::tui::TuiState::animation_elapsed(app),
            );
        }

        // Same protocol as the one-cell spinner fast path: keep ratatui's
        // virtual buffers authoritative, flush the diff inside a synchronized
        // update, and preserve the user's cursor position.
        crossterm::queue!(
            terminal.backend_mut(),
            BeginSynchronizedUpdate,
            SavePosition
        )?;
        terminal.flush()?;
        crossterm::queue!(
            terminal.backend_mut(),
            RestorePosition,
            EndSynchronizedUpdate
        )?;
        // Retain exactly the flushed cells. Re-rendering samples a later clock
        // and doubles scene work while potentially diverging from the screen.
        self.remember_partial_frame(terminal.current_buffer_mut(), area);
        self.swap_after_animation_frame(terminal);
        terminal.backend_mut().flush()?;
        // Without this the animation-only path was invisible in `draw-stats`:
        // `partial_repaints` stayed at 0 while this path served ~60 repaints a
        // second, which reads as "the cheap path never runs" and sends anyone
        // debugging redraw cost down the wrong branch.
        crate::tui::ui::note_idle_animation_partial_repaint();
        Ok(true)
    }

    pub(in crate::tui::app) fn draw_full(
        &mut self,
        app: &mut App,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        // Painting a frame is progress, including during long streaming turns.
        crate::logging::watchdog::beat("tui.draw");
        if crate::tui::terminal_events::take_theme_redraw() {
            app.force_full_repaint = true;
        }
        app.refresh_terminal_title_metrics();
        app.sync_herdr_agent_state();
        app.poll_oauth_account_telemetry();
        app.enter_idle_hibernation(self.last_frame.as_ref());
        let invalidation = full_frame_invalidation(app.force_full_redraw, app.force_full_repaint);
        let force_full_redraw = invalidation != FullFrameInvalidation::None;
        // Wrap the whole frame (optional clear + diff flush) in a synchronized update so the
        // terminal applies every cell change atomically. Without this, ratatui's crossterm
        // backend streams cells one-by-one and eagerly-repainting terminals (and slow/remote or
        // multiplexed sessions) show visible flicker. See issue #282.
        let sync = crossterm::execute!(terminal.backend_mut(), BeginSynchronizedUpdate).is_ok();
        match invalidation {
            FullFrameInvalidation::HardClear => {
                terminal.clear()?;
                self.invalidate();
            }
            FullFrameInvalidation::SoftRepaint => {
                invalidate_previous_terminal_buffer(terminal);
                self.invalidate();
            }
            FullFrameInvalidation::None => {}
        }
        app.force_full_redraw = false;
        app.force_full_repaint = false;

        // Take the previous frame so its allocation can be reused below
        // (`clone_from`) instead of allocating a whole new buffer per frame.
        let stored_frame = self.last_frame.take();
        let previous_frame = stored_frame.as_ref();
        let draw_start = Instant::now();
        let mut render_elapsed = Duration::ZERO;
        super::super::oauth_telemetry::begin_frame();
        let completed = terminal.draw(|frame| {
            let render_start = Instant::now();
            crate::tui::ui::draw(frame, app);
            render_elapsed = render_start.elapsed();
        })?;
        let total_elapsed = draw_start.elapsed();
        // ratatui-jcode reports how many cells its own diff emitted, so there is
        // no second full-buffer comparison here.
        let changed_cells = previous_frame
            .filter(|_| crate::tui::ui::changed_cells_wanted())
            .filter(|previous| previous.area == completed.buffer.area)
            .map(|_| completed.flushed_updates);
        let total_cells = Some(completed.buffer.content.len());
        let completed_buffer = match stored_frame {
            Some(mut buffer) => {
                // Reuse the Vec and skip unchanged cells on sparse frames.
                update_retained_frame(&mut buffer, completed.buffer, completed.flushed_updates);
                buffer
            }
            None => completed.buffer.clone(),
        };
        // `completed` borrows the terminal; it is unused past this point, so the
        // borrow ends here (NLL) before we touch the backend again below.
        let frame_released =
            !sync || crossterm::execute!(terminal.backend_mut(), EndSynchronizedUpdate).is_ok();
        if frame_released {
            app.acknowledge_rendered_oauth_notice(&completed_buffer);
        }
        crate::tui::ui::record_draw_call_attribution(crate::tui::ui::DrawCallAttribution {
            timestamp_ms: crate::tui::ui::wall_clock_ms(),
            total_ms: total_elapsed.as_secs_f64() * 1000.0,
            render_ms: render_elapsed.as_secs_f64() * 1000.0,
            backend_flush_ms: total_elapsed.saturating_sub(render_elapsed).as_secs_f64() * 1000.0,
            changed_cells,
            total_cells,
            force_full_redraw,
            input: crate::tui::ui::frame_input_attribution_snapshot(),
        });
        if crate::tui::ui::last_idle_animation_area().is_some() {
            crate::tui::ui::note_idle_animation_full_repaint();
        }
        self.last_theme = jcode_tui_style::theme_mode();
        self.last_frame = Some(completed_buffer);
        app.finish_idle_hibernation_frame();
        self.last_full_frame_at = Some(Instant::now());
        // A full frame rewrote the whole surface, so ratatui's working buffer no
        // longer matches `last_frame` outside the animated rows. Force the next
        // animation-only repaint to re-seed before it trusts that again.
        self.seeded_animation_area = None;
        // This frame drew the composer as it is now, so the animation-only path
        // may reuse it again until the input changes.
        if self.last_full_frame_input != app.input {
            self.last_full_frame_input.clear();
            self.last_full_frame_input.push_str(&app.input);
        }
        // Close the key-to-paint clock here rather than at render time: the user
        // sees the keystroke when the frame reaches the terminal, so anything
        // before the flush would understate the latency they feel.
        crate::tui::ui::note_frame_painted();
        Ok(())
    }

    pub(in crate::tui::app) fn draw_status_spinner_only(
        &mut self,
        app: &App,
        terminal: &mut DefaultTerminal,
    ) -> Result<bool> {
        let status_symbol = status_spinner_only_symbol(app);
        if status_symbol.is_none() {
            return Ok(false);
        }
        if self.last_theme != jcode_tui_style::theme_mode() {
            return Ok(false);
        }
        let Some(previous_frame) = self.last_frame.as_ref() else {
            return Ok(false);
        };
        let status_area = crate::tui::ui::last_status_area();
        let Some((symbol, area)) = status_symbol.zip(status_area) else {
            return Ok(false);
        };
        if !render_status_spinner_into_buffer(previous_frame, area, symbol) {
            return Ok(false);
        }

        if terminal.current_buffer_mut().area != previous_frame.area {
            return Ok(false);
        }
        let mut cell = previous_frame[(area.x, area.y)].clone();
        cell.set_symbol(symbol)
            .set_style(status_spinner_patch_style());

        // Keep retained buffers synchronized while saving/restoring the cursor.
        // The synchronized update makes this single-cell patch atomic (#282).
        crossterm::queue!(
            terminal.backend_mut(),
            BeginSynchronizedUpdate,
            SavePosition
        )?;
        let patch_result = terminal.draw_retained_cell((area.x, area.y).into(), cell.clone());
        let cleanup_result = crossterm::queue!(
            terminal.backend_mut(),
            RestorePosition,
            EndSynchronizedUpdate
        );
        let patched = patch_result?;
        cleanup_result?;
        if patched && let Some(previous) = self.last_frame.as_mut() {
            previous[(area.x, area.y)] = cell;
        }
        terminal.backend_mut().flush()?;
        // The working buffer remains reset. A later animation repaint must seed it.
        self.seeded_animation_area = None;
        if !patched {
            return Ok(false);
        }
        crate::tui::ui::note_idle_animation_partial_repaint();
        Ok(true)
    }
}

fn render_status_spinner_into_buffer(buffer: &Buffer, area: Rect, symbol: &str) -> bool {
    area.width > 0
        && area.height > 0
        && buffer
            .cell((area.x, area.y))
            .is_some_and(|cell| jcode_tui_style::theme::is_activity_indicator_frame(cell.symbol()))
        && !symbol.is_empty()
}

#[cfg(test)]
fn render_status_spinner_into_buffer_mut(buffer: &mut Buffer, area: Rect, symbol: &str) {
    buffer.set_stringn(
        area.x,
        area.y,
        symbol,
        1,
        // The spinner cell is patched outside the full-frame draw, so apply
        // light-theme adaptation here explicitly (no-op on dark themes).
        status_spinner_patch_style(),
    );
}

fn status_spinner_patch_style() -> Style {
    Style::default().fg(jcode_tui_style::adapt_foreground_for_display(
        jcode_tui_style::theme::ai_color(),
        ratatui::style::Color::Reset,
    ))
}

#[cfg(test)]
#[path = "../run_shell_tests.rs"]
mod tests;
