// Purpose: Order todos into phases and lanes and lay out the compact plan and the expanded checklist.
// Invariants: The host owns the todo status. Focus is the first active item, or else the first unfinished one.
// Outbound module/file tree:
// crates/jcode-gpui-components/src/pinned_todo.rs
// ├── crates/jcode-gpui-components/src/pinned_todo/parts.rs
// ├── crates/jcode-gpui-components/src/pinned_todo/tests.rs
// ├── external: gpui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-gpui-components/src/pinned_todo.rs
// ├── crates/jcode-gpui-components/src/pinned_todo/parts.rs
// └── crates/jcode-gpui-components/src/pinned_todo/tests.rs
//! The same compact plan and expanded checklist for desktop and touch. Only
//! borrow the fields we paint: the two clients can update their SDKs separately.
use gpui::{AnyElement, Div, FontWeight, Pixels, div, prelude::*, px};

mod parts;

#[derive(Clone, Copy, Default)]
pub struct Task<'a> {
    pub text: &'a str,
    /// Canonical todo status from the host's SDK.
    pub status: &'a str,
    pub phase: Option<u32>,
    pub lane: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub auth: Option<&'a str>,
    pub waiting: bool,
    pub waiting_reason: Option<&'a str>,
    pub blocked_by: &'a [String],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Done,
    Cancelled,
    Active,
    SelfActive,
    Open,
    Blocked,
    Auth,
}

fn clean(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

// GPUI treats hard breaks as distinct paragraphs even when wrapping is off.
fn compact_text(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(['\r', '\n']) {
        text.split_whitespace().collect::<Vec<_>>().join(" ").into()
    } else {
        text.into()
    }
}

impl Task<'_> {
    fn mark(&self) -> Mark {
        match self.status {
            "completed" => Mark::Done,
            "cancelled" => Mark::Cancelled,
            _ if clean(self.auth).is_some() => Mark::Auth,
            _ if self.waiting || !self.blocked_by.is_empty() => Mark::Blocked,
            "in_progress" if self.owner == Some("@self") => Mark::SelfActive,
            "in_progress" => Mark::Active,
            _ => Mark::Open,
        }
    }

    fn finished(&self) -> bool {
        matches!(self.mark(), Mark::Done | Mark::Cancelled)
    }

    fn note(&self) -> Option<String> {
        match self.mark() {
            Mark::Auth => clean(self.auth).map(str::to_owned),
            Mark::Blocked => clean(self.waiting_reason)
                .filter(|_| self.waiting)
                .map(str::to_owned)
                .or_else(|| {
                    (!self.blocked_by.is_empty())
                        .then(|| format!("after {}", self.blocked_by.join(", ")))
                }),
            _ => None,
        }
    }
}

fn focus(tasks: &[Task<'_>]) -> Option<usize> {
    tasks
        .iter()
        .position(|t| matches!(t.mark(), Mark::Active | Mark::SelfActive))
        .or_else(|| tasks.iter().position(|t| !t.finished()))
}

#[derive(Default)]
struct Phase<'a> {
    number: Option<u32>,
    lanes: Vec<Lane<'a>>,
}

struct Lane<'a> {
    name: Option<&'a str>,
    items: Vec<usize>,
}

impl Phase<'_> {
    fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.lanes
            .iter()
            .flat_map(|lane| lane.items.iter().copied())
    }
}

/// Preserve the server's order of first appearance, not numeric phase order.
/// Older, unphased lists get a single strip without a synthetic phase number.
fn phases<'a>(tasks: &[Task<'a>]) -> Vec<Phase<'a>> {
    let mut phases = Vec::<Phase>::new();
    for (index, task) in tasks.iter().enumerate() {
        let phase = match phases.iter().position(|p| p.number == task.phase) {
            Some(i) => &mut phases[i],
            None => phases.push_mut(Phase {
                number: task.phase,
                ..Default::default()
            }),
        };
        let name = clean(task.lane);
        match phase.lanes.iter_mut().find(|lane| lane.name == name) {
            Some(lane) => lane.items.push(index),
            None => phase.lanes.push(Lane {
                name,
                items: vec![index],
            }),
        }
    }
    phases
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Progress {
    done: usize,
    total: usize,
}

impl Progress {
    fn with_totals(self, totals: Option<(usize, usize)>) -> (Self, bool) {
        if let Some((done, total)) = totals
            && total > self.total
            && done >= self.done
            && done <= total
            && total - done >= self.total - self.done
        {
            return (Self { done, total }, true);
        }
        (self, false)
    }

    fn count<'a>(items: impl Iterator<Item = &'a Task<'a>>) -> Self {
        let mut progress = Self::default();
        for item in items {
            match item.mark() {
                Mark::Cancelled => continue,
                Mark::Done => progress.done += 1,
                _ => {}
            }
            progress.total += 1;
        }
        progress
    }
    fn label(&self) -> String {
        if self.total == 0 {
            "cancelled".into()
        } else if self.total == self.done {
            "✓ done".into()
        } else {
            format!("{}/{}", self.done, self.total)
        }
    }
}

/// Optional desktop hooks. Text selection and hover tips belong to the
/// host, not to the layout or to a second copy of the card.
pub trait Decorations {
    fn text(&self, _key: String, text: &str) -> AnyElement {
        text.to_owned().into_any_element()
    }
    fn marker(&self, _index: usize, mark: Div) -> AnyElement {
        mark.into_any_element()
    }
}
impl Decorations for () {}

pub struct PinnedTodo<'a> {
    pub title: Option<&'a str>,
    pub intention: Option<&'a str>,
    pub understanding: Option<&'a str>,
    pub tasks: &'a [Task<'a>],
    pub expanded: bool,
    pub dark: bool,
    pub font_size: fn(f32) -> Pixels,
}

impl PinnedTodo<'_> {
    /// Height-constrained hosts can keep both the request and the authoritative
    /// count visible when a keyboard leaves no space for the full summary.
    pub fn render_inline(&self, totals: Option<(usize, usize)>) -> Div {
        let (progress, _) = Progress::count(self.tasks.iter()).with_totals(totals);
        let text = self
            .intention_text()
            .or_else(|| focus(self.tasks).map(|i| self.tasks[i].text))
            .unwrap_or("Tasks");
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                self.label(12., self.intent_color())
                    .debug_selector(|| "pinned-todo-intention".into())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(compact_text(text).into_owned()),
            )
            .child(
                self.label(11., self.meta())
                    .debug_selector(|| "pinned-todo-count".into())
                    .flex_none()
                    .child(progress.label()),
            )
            .child(
                self.label(11., self.meta())
                    .debug_selector(|| "pinned-todo-chevron".into())
                    .flex_none()
                    .child("▾"),
            )
    }

    /// Returns plain content so each host can attach its own hit target, frame,
    /// height budget and scroll id. Swipe previews can remain entirely inert.
    pub fn render(&self, decorations: &impl Decorations) -> Div {
        self.render_with_progress(decorations, None)
    }

    /// `totals` is the whole plan's (completed, non-cancelled) count when
    /// the host received only a window of real tasks. Never infer phase totals
    /// from a window, even if its phase numbers happen to look sequential.
    pub fn render_with_progress(
        &self,
        decorations: &impl Decorations,
        totals: Option<(usize, usize)>,
    ) -> Div {
        let (progress, windowed) = Progress::count(self.tasks.iter()).with_totals(totals);
        // Full SDK lists may have thousands of lanes. Collapsed cards only
        // need the first open phase, the overall rail and a single focus row.
        let large = self.tasks.len() > 200;
        let phases = if !self.expanded && (large || windowed) {
            Vec::new()
        } else {
            phases(self.tasks)
        };
        let current = phases
            .iter()
            .position(|p| p.indices().any(|i| !self.tasks[i].finished()));
        let phase_color = |n: usize| {
            if current == Some(n) {
                self.active()
            } else if phases[n].indices().all(|i| self.tasks[i].finished()) {
                self.done()
            } else {
                self.meta()
            }
        };
        let phase_number = if large || windowed {
            self.tasks
                .iter()
                .find(|t| !t.finished())
                .and_then(|t| t.phase)
        } else {
            current.and_then(|n| phases[n].number)
        };
        let header = div()
            .debug_selector(|| "pinned-todo-progress".into())
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .when_some(phase_number, |d, number| {
                let sequential = phases
                    .iter()
                    .enumerate()
                    .all(|(i, p)| p.number == Some(i as u32 + 1));
                let label = if !windowed && !large && sequential && phases.len() > 1 {
                    format!("Phase {number}/{}", phases.len())
                } else {
                    format!("Phase {number}")
                };
                d.child(
                    self.label(12., self.active())
                        .debug_selector(|| "pinned-todo-current".into())
                        .min_w_0()
                        .truncate()
                        .child(label),
                )
            })
            .child(self.rail(if windowed || large { &[] } else { &phases }, &progress))
            .child(
                self.label(
                    12.,
                    if progress.done == progress.total && progress.total > 0 {
                        self.done()
                    } else {
                        self.meta()
                    },
                )
                .debug_selector(|| "pinned-todo-count".into())
                .flex_none()
                .child(if (windowed || large) && progress.total > 0 {
                    format!("{}/{}", progress.done, progress.total)
                } else {
                    progress.label()
                }),
            )
            .child(
                self.label(12., self.meta())
                    .debug_selector(|| "pinned-todo-chevron".into())
                    .flex_none()
                    .child(if self.expanded { "▴" } else { "▾" }),
            );
        let card = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(self.intent(decorations))
            .child(header);
        if !self.expanded {
            return card.children(self.summary(decorations));
        }
        let mut body = div()
            .debug_selector(|| "todo-card-body".into())
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(windowed, |d| {
                let kind = if progress.done == progress.total {
                    "Completed"
                } else {
                    "Active"
                };
                d.child(
                    self.label(11., self.meta())
                        .debug_selector(|| "pinned-todo-window".into())
                        .child(format!("{kind} window · {} items shown", self.tasks.len())),
                )
            });
        let mut group = 0;
        for (n, phase) in phases.iter().enumerate() {
            if let Some(number) = phase.number {
                let color = phase_color(n);
                body = body.child(
                    div()
                        .debug_selector(|| format!("pinned-todo-phase-{number}"))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(
                            self.label(12., color)
                                .font_weight(FontWeight::BOLD)
                                .child(format!("Phase {number}")),
                        )
                        .when(!windowed, |d| {
                            let p = Progress::count(phase.indices().map(|i| &self.tasks[i]));
                            d.child(self.label(11., color).child(p.label()))
                        })
                        .when(current == Some(n), |d| {
                            d.child(self.label(10., color).child("current"))
                        }),
                );
            }
            let named = phase.lanes.iter().any(|l| l.name.is_some());
            for lane in &phase.lanes {
                let id = group;
                group += 1;
                if named {
                    let owner = lane
                        .items
                        .iter()
                        .find_map(|&i| clean(self.tasks[i].owner).filter(|s| *s != "@self"));
                    body =
                        body.child(
                            div()
                                .debug_selector(|| "pinned-todo-lane".into())
                                .flex()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(
                                    self.label(12., self.purple())
                                        .min_w_0()
                                        .max_w_full()
                                        .font_weight(FontWeight::BOLD)
                                        .child(decorations.text(
                                            format!("group-{id}"),
                                            lane.name.unwrap_or("other"),
                                        )),
                                )
                                .when_some(owner, |d, name| {
                                    d.child(
                                        self.label(10., self.meta())
                                            .min_w_0()
                                            .max_w_full()
                                            .truncate()
                                            .rounded_full()
                                            .px(px(5.))
                                            .bg(self.meta().opacity(0.12))
                                            .child(name.to_owned()),
                                    )
                                })
                                .when(!large && lane.items.len() <= 16, |d| {
                                    d.child(self.dots(lane.items.iter().copied()))
                                }),
                        );
                }
                for (row, &i) in lane.items.iter().enumerate() {
                    body = body.child(self.row(i, format!("task-{id}-{row}"), decorations));
                }
            }
        }
        card.child(body)
    }
}

#[cfg(test)]
mod tests;
