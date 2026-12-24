// Purpose: Draw the colors, marks, header, rows and progress bar of the pinned plan.
// Invariants: Every color has a dark and a light value.
// Outbound module/file tree:
// crates/jcode-gpui-components/src/pinned_todo/parts.rs
// ├── crates/jcode-gpui-components/src/pinned_todo.rs
// └── external: gpui [runtime]
// Inbound consuming file tree:
// crates/jcode-gpui-components/src/pinned_todo/parts.rs
// └── crates/jcode-gpui-components/src/pinned_todo.rs
use super::{Decorations, Mark, Phase, PinnedTodo, Progress, clean, compact_text, focus};
use gpui::{Div, FontWeight, Hsla, div, prelude::*, px, rgb};

impl PinnedTodo<'_> {
    pub(super) fn color(&self, dark: u32, light: u32) -> Hsla {
        rgb(if self.dark { dark } else { light }).into()
    }
    pub(super) fn meta(&self) -> Hsla {
        self.color(0x9ba5b4, 0x555963)
    }
    pub(super) fn done(&self) -> Hsla {
        self.color(0x67bc70, 0x26733c)
    }
    pub(super) fn active(&self) -> Hsla {
        self.color(0x79aaff, 0x235bb2)
    }
    pub(super) fn warning(&self) -> Hsla {
        self.color(0xefb565, 0x84510b)
    }
    pub(super) fn purple(&self) -> Hsla {
        self.color(0xc4a8ee, 0x694293)
    }
    pub(super) fn error(&self) -> Hsla {
        self.color(0xe4878f, 0xa43641)
    }
    pub(super) fn label(&self, size: f32, color: Hsla) -> Div {
        div().text_size((self.font_size)(size)).text_color(color)
    }
    pub(super) fn symbol(&self, mark: Mark, row: bool) -> Div {
        let (glyph, color) = match mark {
            Mark::Done => (if row { "✓" } else { "●" }, self.done()),
            Mark::Cancelled => ("×", self.error()),
            Mark::Active => ("●", self.active()),
            Mark::SelfActive => ("●", self.color(0xffc864, 0x915900)),
            Mark::Auth => ("✋", self.warning()),
            Mark::Blocked => ("⊘", self.warning()),
            Mark::Open => ("○", self.color(0x8993a3, 0x666978)),
        };
        self.label(if row { 13. } else { 11. }, color)
            .flex_none()
            .child(glyph)
    }
    pub(super) fn dots(&self, indices: impl Iterator<Item = usize>) -> Div {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .flex_wrap()
            .children(indices.map(|i| self.symbol(self.tasks[i].mark(), false)))
    }
    pub(super) fn intention_text(&self) -> Option<&str> {
        clean(self.intention)
            .or_else(|| clean(self.title))
            .or_else(|| {
                // Completed desktop plans can have only a lane name, no plan metadata.
                let lane = clean(self.tasks.first()?.lane)?;
                self.tasks
                    .iter()
                    .all(|t| t.finished() && clean(t.lane) == Some(lane))
                    .then_some(lane)
            })
    }
    pub(super) fn intent_color(&self) -> Hsla {
        let gray = self.color(0xb9bfc9, 0x464c56);
        let tint = match clean(self.understanding) {
            Some("clear") => self.done(),
            Some("partial") => self.warning(),
            Some("uncertain") => self.error(),
            _ => return gray,
        };
        gray.blend(tint.opacity(0.22))
    }

    pub(super) fn intent(&self, decorations: &impl Decorations) -> Option<Div> {
        let text = self.intention_text()?;
        let text = if self.expanded {
            text.into()
        } else {
            compact_text(text)
        };
        let line = (self.font_size)(17.);
        Some(
            self.label(13., self.intent_color())
                .debug_selector(|| "pinned-todo-intention".into())
                .font_weight(FontWeight::MEDIUM)
                .line_height(line)
                .w_full()
                .min_w_0()
                .when(!self.expanded, |d| {
                    d.line_clamp(2).text_ellipsis().max_h(line * 2.)
                })
                .child(decorations.text("intention".into(), &text)),
        )
    }

    // Keep the overview one line even with hundreds of tasks. Each segment
    // shows a phase's completion, falling back to the overall ratio for long plans.
    pub(super) fn rail(&self, phases: &[Phase<'_>], progress: &Progress) -> Div {
        let segment = |p: &Progress| {
            div()
                .flex_1()
                .min_w_0()
                .h(px(4.))
                .rounded_full()
                .bg(self.meta().opacity(0.24))
                .when(p.done > 0, |d| {
                    d.child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(self.done())
                            .w(gpui::relative(p.done as f32 / p.total as f32)),
                    )
                })
        };
        let rail = div()
            .debug_selector(|| "pinned-todo-rail".into())
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .gap(px(3.));
        if phases.len() <= 1 || phases.len() > 8 {
            rail.child(segment(progress))
        } else {
            rail.children(
                phases.iter().map(|phase| {
                    segment(&Progress::count(phase.indices().map(|i| &self.tasks[i])))
                }),
            )
        }
    }

    pub(super) fn summary(&self, decorations: &impl Decorations) -> Option<Div> {
        // A sign-in request takes priority over work that can proceed unattended.
        let index = self
            .tasks
            .iter()
            .position(|t| t.mark() == Mark::Auth)
            .or_else(|| focus(self.tasks))?;
        let task = &self.tasks[index];
        let mark = task.mark();
        let note = task.note();
        let text = compact_text(note.as_deref().unwrap_or(task.text));
        let color = if note.is_some() {
            self.warning()
        } else {
            self.meta()
        };
        Some(
            div()
                .debug_selector(|| "todo-card-body".into())
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(decorations.marker(index, self.symbol(mark, false)))
                .child(
                    self.label(12., color)
                        .debug_selector(move || {
                            if mark == Mark::Auth {
                                "pinned-todo-blocker".into()
                            } else {
                                "todo-row-content".into()
                            }
                        })
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(decorations.text(format!("summary-{index}"), &text)),
                ),
        )
    }

    pub(super) fn row(&self, index: usize, key: String, decorations: &impl Decorations) -> Div {
        let task = &self.tasks[index];
        let mark = task.mark();
        let color = match mark {
            Mark::Done | Mark::Cancelled => self.meta(),
            _ => self.color(0xb5c8e2, 0x303d50),
        };
        div()
            .debug_selector(|| "todo-row".into())
            .w_full()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(decorations.marker(index, self.symbol(mark, true).w((self.font_size)(14.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        self.label(13., color)
                            .debug_selector(|| "todo-row-content".into())
                            .when(mark == Mark::Cancelled, |d| d.line_through())
                            .child(decorations.text(key, task.text)),
                    )
                    .when_some(task.note(), |d, note| {
                        d.child(self.label(11., self.warning()).child(note))
                    }),
            )
    }
}
