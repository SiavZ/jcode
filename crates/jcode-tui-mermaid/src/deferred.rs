// Purpose: Queue diagram renders by hash, target width and profile and publish completion epochs.
// Invariants: Coalesce equivalent requests, supersede only related streaming work and batch notifications.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/inline_levels.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// └── crates/jcode-tui-mermaid/src/render_profile.rs
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/streaming.rs
// └── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/incremental_prepare.rs
use super::*;
use crate::diagram_cache::cached_width_satisfies;

use crate::cache_render::{
    MAX_EDGES, MAX_NODES, calculate_render_size, estimate_diagram_size,
    render_mermaid_sized_internal,
};

/// Monotonic epoch bumped when a deferred background render completes.
/// UI markdown caches key off this so placeholder-only cached entries are
/// naturally refreshed on the next redraw.
static DEFERRED_RENDER_EPOCH: AtomicU64 = AtomicU64::new(1);

type PendingRenderKey = (u64, u32, RenderProfile);
type PendingRenderMap = HashMap<PendingRenderKey, PendingDeferredRender>;

/// Background mermaid renders currently queued or in flight, keyed by
/// (content hash, target width, render profile).
pub(super) static PENDING_RENDER_REQUESTS: LazyLock<Mutex<PendingRenderMap>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Sender for the shared deferred Mermaid render worker.
static DEFERRED_RENDER_TX: OnceLock<mpsc::Sender<DeferredRenderTask>> = OnceLock::new();

#[derive(Debug, Clone, Default)]
pub(super) struct PendingDeferredRender {
    register_active: bool,
    terminal_width: Option<u16>,
    content: String,
    stream_scope: Option<u64>,
}

#[derive(Debug, Clone)]
struct DeferredRenderTask {
    content: String,
    terminal_width: Option<u16>,
    render_key: (u64, u32, RenderProfile),
}

pub(super) fn bump_deferred_render_epoch() {
    DEFERRED_RENDER_EPOCH.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.deferred_epoch_bumps += 1;
    }
}

pub fn deferred_render_epoch() -> u64 {
    DEFERRED_RENDER_EPOCH.load(Ordering::Relaxed)
}

/// Test-only: advance the deferred-render epoch as if a background render
/// just completed, so cache layers that stamp pending placeholders can be
/// exercised deterministically without racing the real worker thread.
pub fn debug_bump_deferred_render_epoch_for_tests() {
    bump_deferred_render_epoch();
}

/// Announce that some other deferred renderer (e.g. the LaTeX image worker)
/// finished, so the shared epoch advances and UI caches holding placeholder
/// content rebuild on the next frame.
pub fn notify_deferred_render_completed() {
    bump_deferred_render_epoch();
    crate::notify_render_completed();
}

fn deferred_render_sender() -> &'static mpsc::Sender<DeferredRenderTask> {
    DEFERRED_RENDER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<DeferredRenderTask>();
        if let Err(err) = std::thread::Builder::new()
            .name("jcode-mermaid-deferred".to_string())
            .spawn(move || deferred_render_worker(rx))
        {
            crate::log_warn(&format!(
                "Failed to spawn mermaid deferred worker, falling back to synchronous rendering: {}",
                err
            ));
        }
        tx
    })
}

fn deferred_render_worker(rx: mpsc::Receiver<DeferredRenderTask>) {
    deferred_render_worker_with(rx, render_deferred_task, || {
        bump_deferred_render_epoch();
        crate::notify_render_completed();
    });
}

fn deferred_render_worker_with<T>(
    rx: mpsc::Receiver<T>,
    mut render: impl FnMut(T) -> bool,
    mut notify: impl FnMut(),
) {
    loop {
        let Ok(task) = rx.recv() else {
            return;
        };
        let mut rendered_any = render(task);
        // Drain tasks queued while this one rendered before bumping the epoch:
        // each bump invalidates prepared-body caches, so a burst of diagrams
        // must not force one full transcript rebuild per diagram.
        // Keep a replenished queue from postponing UI wakeups indefinitely.
        for next in rx.try_iter().take(31) {
            rendered_any |= render(next);
        }
        // Skip tasks (pending request already gone) never changed render
        // output, so an all-skipped batch must not invalidate anything.
        if rendered_any {
            notify();
        }
    }
}

/// Render one deferred task. Returns false when the task was skipped because
/// its pending request is gone (stale geometry the UI already abandoned);
/// a skipped task must not count as a completed render for wakeup purposes.
fn render_deferred_task(task: DeferredRenderTask) -> bool {
    let register_active = match PENDING_RENDER_REQUESTS.lock() {
        Ok(pending) => pending
            .get(&task.render_key)
            .map(|request| request.register_active),
        Err(poisoned) => poisoned
            .into_inner()
            .get(&task.render_key)
            .map(|request| request.register_active),
    };

    let Some(register_active) = register_active else {
        if let Ok(mut state) = MERMAID_DEBUG.lock() {
            state.stats.deferred_worker_skips += 1;
        }
        return false;
    };

    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.deferred_worker_renders += 1;
    }

    let profile = task.render_key.2;
    with_preferred_aspect_ratio(profile.preferred_aspect_ratio(), || {
        render_mermaid_sized_internal(&task.content, task.terminal_width, register_active)
    });

    if let Ok(mut pending) = PENDING_RENDER_REQUESTS.lock() {
        pending.remove(&task.render_key);
    }
    true
}

pub(crate) fn is_likely_stream_update(previous: &str, next: &str) -> bool {
    let previous = previous.trim_end();
    let next = next.trim_end();
    if previous == next || previous.len().min(next.len()) < 16 {
        return false;
    }
    next.starts_with(previous) || previous.starts_with(next)
}

/// Streaming-friendly Mermaid rendering.
///
/// If the diagram is already cached, returns it immediately. Otherwise this
/// queues the heavy render work onto a background thread and returns `None`
/// so the caller can keep the UI responsive with a lightweight placeholder.
pub fn render_mermaid_deferred(content: &str, terminal_width: Option<u16>) -> Option<RenderResult> {
    render_mermaid_deferred_with_registration(content, terminal_width, false)
}

pub fn render_mermaid_deferred_with_registration(
    content: &str,
    terminal_width: Option<u16>,
    register_active: bool,
) -> Option<RenderResult> {
    render_mermaid_deferred_inner(content, terminal_width, register_active, None)
}

pub fn render_mermaid_deferred_with_stream_scope(
    content: &str,
    terminal_width: Option<u16>,
    stream_scope: u64,
) -> Option<RenderResult> {
    render_mermaid_deferred_inner(content, terminal_width, false, Some(stream_scope))
}

fn render_mermaid_deferred_inner(
    content: &str,
    terminal_width: Option<u16>,
    register_active: bool,
    stream_scope: Option<u64>,
) -> Option<RenderResult> {
    let hash = hash_content(content);
    crate::remember_mermaid_source(hash, content);
    let (node_count, edge_count) = estimate_diagram_size(content);

    if node_count > MAX_NODES || edge_count > MAX_EDGES {
        return Some(RenderResult::Error(format!(
            "Diagram too complex ({} nodes, {} edges). Max: {} nodes, {} edges.",
            node_count, edge_count, MAX_NODES, MAX_EDGES
        )));
    }

    let (target_width, _) = calculate_render_size(node_count, edge_count, terminal_width);
    let target_width_u32 = target_width as u32;
    let render_profile = current_render_profile();

    if let Some(cached) =
        get_cached_diagram_for_profile(hash, Some(target_width_u32), render_profile)
    {
        if register_active {
            register_active_diagram(hash, cached.width, cached.height, None);
        }
        return Some(RenderResult::Image {
            hash,
            path: cached.path,
            width: cached.width,
            height: cached.height,
        });
    }

    if let Some(err) = RENDER_ERRORS
        .lock()
        .map_or(None, |errors| errors.get(&hash).cloned())
    {
        return Some(RenderResult::Error(err));
    }

    let render_key = (hash, target_width_u32, render_profile);
    let should_enqueue =
        match PENDING_RENDER_REQUESTS.lock() {
            Ok(mut pending) => {
                let mut superseded = 0u64;
                pending.retain(|(_, pending_width, pending_profile), request| {
                    let same_stream_scope =
                        request.stream_scope.is_some() && request.stream_scope == stream_scope;
                    let same_profile = *pending_profile == render_profile;
                    let same_terminal_width = request.terminal_width == terminal_width;
                    let compatible_width =
                        cached_width_satisfies(*pending_width, Some(target_width_u32))
                            || cached_width_satisfies(target_width_u32, Some(*pending_width));
                    let supersede = same_stream_scope
                        && same_profile
                        && same_terminal_width
                        && compatible_width
                        && is_likely_stream_update(&request.content, content);
                    if supersede {
                        superseded = superseded.saturating_add(1);
                    }
                    !supersede
                });
                if superseded > 0
                    && let Ok(mut state) = MERMAID_DEBUG.lock()
                {
                    state.stats.deferred_superseded =
                        state.stats.deferred_superseded.saturating_add(superseded);
                }

                if let Some((_, existing_request)) = pending.iter_mut().find(
                    |((pending_hash, pending_width, pending_profile), _)| {
                        *pending_hash == hash
                            && *pending_profile == render_profile
                            && cached_width_satisfies(*pending_width, Some(target_width_u32))
                    },
                ) {
                    if register_active {
                        existing_request.register_active = true;
                    }
                    if let Ok(mut state) = MERMAID_DEBUG.lock() {
                        state.stats.deferred_deduped += 1;
                    }
                    false
                } else {
                    match pending.entry(render_key) {
                        Entry::Occupied(mut occupied) => {
                            if register_active {
                                occupied.get_mut().register_active = true;
                            }
                            if let Ok(mut state) = MERMAID_DEBUG.lock() {
                                state.stats.deferred_deduped += 1;
                            }
                            false
                        }
                        Entry::Vacant(vacant) => {
                            vacant.insert(PendingDeferredRender {
                                register_active,
                                terminal_width,
                                content: content.to_string(),
                                stream_scope,
                            });
                            if let Ok(mut state) = MERMAID_DEBUG.lock() {
                                state.stats.deferred_enqueued += 1;
                            }
                            true
                        }
                    }
                }
            }
            Err(_) => {
                return Some(render_mermaid_sized_internal(
                    content,
                    terminal_width,
                    register_active,
                ));
            }
        };

    if should_enqueue {
        let task = DeferredRenderTask {
            content: content.to_string(),
            terminal_width,
            render_key,
        };
        if deferred_render_sender().send(task).is_err() {
            if let Ok(mut pending) = PENDING_RENDER_REQUESTS.lock() {
                pending.remove(&render_key);
            }
            return Some(render_mermaid_sized_internal(
                content,
                terminal_width,
                register_active,
            ));
        }
    }

    None
}

#[cfg(test)]
mod deferred_batch_tests {
    use super::*;

    #[test]
    fn deferred_worker_batches_mixed_tasks_and_skips_empty_batches() {
        for (tasks, expected_wakes) in [
            (vec![], 0),
            (vec![false; 65], 0),
            (vec![false, true, false, true], 1),
            (vec![true; 65], 3),
        ] {
            let (tx, rx) = mpsc::channel();
            let expected_count = tasks.len();
            for rendered in tasks {
                tx.send(rendered).unwrap();
            }
            drop(tx);
            let mut processed = 0;
            let mut wakes = 0;
            deferred_render_worker_with(
                rx,
                |rendered| {
                    processed += 1;
                    rendered
                },
                || wakes += 1,
            );
            assert_eq!(processed, expected_count);
            assert_eq!(wakes, expected_wakes);
        }
    }

    #[test]
    fn abandoned_mermaid_task_does_not_notify() {
        let (tx, rx) = mpsc::channel();
        tx.send(DeferredRenderTask {
            content: "abandoned-latex-toggle-regression".into(),
            terminal_width: Some(80),
            render_key: (u64::MAX - 1908, 80, RenderProfile::default()),
        })
        .unwrap();
        drop(tx);
        let mut wakes = 0;
        deferred_render_worker_with(rx, render_deferred_task, || wakes += 1);
        assert_eq!(
            wakes, 0,
            "skipped tasks must not bump the epoch or wake the UI"
        );
    }
}
