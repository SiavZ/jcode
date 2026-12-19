// Purpose: Check cold layouts, revisits, mutation invalidation, query reuse and parked preview limits.
// Invariants: Compare prepared data and pixels across widths and verify least-recent eviction under both limits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/memory.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── external: chrono [test]
// └── external: ratatui [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
use super::*;
use std::time::{Duration, Instant};

pub(super) fn session(id: usize, turns: usize) -> SessionInfo {
    let now = chrono::Utc::now();
    let messages_preview = (0..turns * 2).map(|i| PreviewMessage {
        role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
        content: if i % 2 == 0 { format!("Prompt {i}: improve resume responsiveness") } else {
            format!("## Response {i}\n\n{}\n```rust\nlet answer = 42;\n```", "A paragraph with `inline code` and enough text to wrap across multiple columns.\n\n- a list entry with more text\n\n".repeat(6))
        },
        tool_calls: Vec::new(), tool_data: None, duration_secs: None, title: None, timestamp: None,
    }).collect();
    SessionInfo {
        id: format!("performance-{id}"),
        parent_id: None,
        short_name: format!("session-{id}"),
        icon: "🐒".into(),
        title: format!("Performance session {id}"),
        message_count: turns * 2,
        user_message_count: turns,
        assistant_message_count: turns,
        created_at: now,
        last_message_time: now,
        last_active_at: Some(now),
        working_dir: None,
        model: None,
        provider_key: None,
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: turns * 1000,
        user_intention: None,
        todo_statuses: Vec::new(),
        first_user_prompt: Some("improve resume responsiveness".into()),
        messages_preview,
        search_index: String::new(),
        server_name: None,
        server_icon: None,
        source: SessionSource::Jcode,
        resume_target: ResumeTarget::JcodeSession {
            session_id: format!("performance-{id}"),
        },
        external_path: None,
    }
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

#[test]
fn cold_preview_viewport_matches_full_wide_then_narrow_layout() {
    let mode = crate::config::DiffDisplayMode::Inline;
    for turns in [0, 1, 8] {
        let item = session(0, turns);
        let picker = SessionPicker::new(vec![item.clone()]);
        let messages: Vec<DisplayMessage> = item
            .messages_preview
            .iter()
            .map(|msg| DisplayMessage {
                role: msg.role.clone(),
                content: msg.content.clone(),
                tool_calls: msg.tool_calls.clone(),
                tool_data: msg.tool_data.clone(),
                title: msg.title.clone(),
                duration_secs: msg.duration_secs,
            })
            .collect();
        for width in [1, 2, 3, 20, 80, 120] {
            for height in [0, 1, 2, 5, 30, 200] {
                let area = Rect::new(0, 0, width, height);
                let actual = picker.build_preview_cache(
                    &item,
                    area,
                    area,
                    tiny_cache(0, 0).key,
                    Alignment::Left,
                    mode,
                );
                // Wrapping and chrome belong to the real chat renderer now.
                let roles: Vec<_> = actual.messages.iter().map(|m| m.role.clone()).collect();
                let expected: Vec<_> = if messages.is_empty() {
                    vec!["system".to_string()]
                } else {
                    messages.iter().map(|m| m.role.clone()).collect()
                };
                assert_eq!(
                    roles, expected,
                    "turns={turns} width={width} height={height}"
                );
            }
        }
    }
}

#[test]
#[ignore = "developer benchmark: stable viewport idle, loaded revisit, clone/hash attribution"]
fn benchmark_resume_stable_frames() {
    let mut picker = SessionPicker::new((0..6).map(|id| session(id, 80)).collect());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    for _ in 0..2 {
        for _ in 0..5 {
            terminal
                .draw(|f| picker.render_preview(f, f.area()))
                .unwrap();
            picker.next();
        }
        terminal
            .draw(|f| picker.render_preview(f, f.area()))
            .unwrap();
        for _ in 0..5 {
            picker.previous();
        }
    }
    let mut idle = Vec::new();
    let mut revisit = Vec::new();
    let mut clone_cost = Vec::new();
    let mut hash_cost = Vec::new();
    let mut accounting_cost = Vec::new();
    for i in 0..40 {
        let start = Instant::now();
        terminal
            .draw(|f| picker.render_preview(f, f.area()))
            .unwrap();
        idle.push(start.elapsed());
        if i % 2 == 0 {
            picker.next();
        } else {
            picker.previous();
        }
        let start = Instant::now();
        terminal
            .draw(|f| picker.render_preview(f, f.area()))
            .unwrap();
        revisit.push(start.elapsed());
        let selected = picker.selected_session().unwrap();
        let start = Instant::now();
        std::hint::black_box(selected.clone());
        clone_cost.push(start.elapsed());
        let start = Instant::now();
        std::hint::black_box(
            picker.preview_content_hash(selected, crate::config::config().display.diff_mode),
        );
        hash_cost.push(start.elapsed());
        let start = Instant::now();
        std::hint::black_box(picker.preview_cache.as_ref().unwrap().estimated_bytes());
        accounting_cost.push(start.elapsed());
    }
    eprintln!(
        "stable preview 80 turns: idle={:.0}us revisit={:.0}us clone={:.0}us full_hash={:.0}us accounting_scan={:.0}us",
        median(idle).as_secs_f64() * 1e6,
        median(revisit).as_secs_f64() * 1e6,
        median(clone_cost).as_secs_f64() * 1e6,
        median(hash_cost).as_secs_f64() * 1e6,
        median(accounting_cost).as_secs_f64() * 1e6
    );
}

fn draw_preview(
    picker: &mut SessionPicker,
    terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
) {
    terminal
        .draw(|frame| picker.render_preview(frame, frame.area()))
        .unwrap();
}

#[test]
fn prepared_preview_revisits_reuse_allocations_and_pixels() {
    let mut picker = SessionPicker::new(vec![session(0, 8), session(1, 8)]);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    draw_preview(&mut picker, &mut terminal);
    let original = terminal.backend().buffer().clone();
    let allocation = picker
        .preview_cache
        .as_ref()
        .unwrap()
        .wrapped_lines
        .as_ptr();
    let key = picker.preview_cache.as_ref().unwrap().key.clone();
    picker.next();
    draw_preview(&mut picker, &mut terminal);
    picker.previous();
    draw_preview(&mut picker, &mut terminal);
    let cached = picker.preview_cache.as_ref().unwrap();
    assert!(cached.key == key);
    assert_eq!(
        cached.wrapped_lines.as_ptr(),
        allocation,
        "revisits must not rebuild or clone wrapped lines"
    );
    assert_eq!(terminal.backend().buffer(), &original);
    draw_preview(&mut picker, &mut terminal);
    assert_eq!(
        picker
            .preview_cache
            .as_ref()
            .unwrap()
            .wrapped_lines
            .as_ptr(),
        allocation
    );
}

#[test]
fn memoized_transcript_hash_invalidates_on_load_mutation_and_reseed() {
    let mut picker = SessionPicker::new(vec![session(0, 2)]);
    let mode = crate::config::config().display.diff_mode;
    let selected = picker.selected_session_ref().unwrap();
    let original = picker.selected_preview_content_hash(selected, mode);
    assert_eq!(
        original,
        Some(picker.preview_content_hash(picker.selected_session().unwrap(), mode))
    );
    picker
        .session_by_ref_mut(selected)
        .unwrap()
        .messages_preview[0]
        .content
        .push_str(" changed");
    let changed = picker.selected_preview_content_hash(selected, mode);
    assert_ne!(changed, original);
    assert_eq!(
        changed,
        Some(picker.preview_content_hash(picker.selected_session().unwrap(), mode))
    );
    picker.preview_extras.insert(
        "performance-0".into(),
        PreviewExtras {
            hidden_prompts: 9,
            ..Default::default()
        },
    );
    assert_ne!(
        changed,
        picker.selected_preview_content_hash(selected, mode),
        "extras remain dynamic"
    );
    let mut preview = picker.selected_session().unwrap().messages_preview.clone();
    preview[1].content = "a loaded transcript replacement".into();
    picker.apply_session_preview("performance-0", preview);
    assert_eq!(
        picker.selected_preview_content_hash(selected, mode),
        Some(picker.preview_content_hash(picker.selected_session().unwrap(), mode))
    );
    picker.reseed_grouped(Vec::new(), vec![session(1, 2)]);
    let selected = picker.selected_session_ref().unwrap();
    assert_eq!(
        picker.selected_preview_content_hash(selected, mode),
        Some(picker.preview_content_hash(picker.selected_session().unwrap(), mode))
    );
    assert_ne!(
        picker.selected_preview_content_hash(selected, mode),
        original
    );
}

#[test]
fn stale_preview_selection_renders_empty_and_does_not_fingerprint() {
    let mut picker = SessionPicker::new(vec![session(0, 2)]);
    let selected = picker.selected_session_ref().unwrap();
    picker.all_sessions.clear();
    let mode = crate::config::config().display.diff_mode;
    assert_eq!(picker.selected_preview_content_hash(selected, mode), None);
    assert!(picker.preview_fingerprints.borrow().is_empty());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    draw_preview(&mut picker, &mut terminal);
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("No session selected"));
    assert!(picker.preview_cache.is_none());
}

#[test]
fn missing_preview_is_a_cache_miss_and_rebuilds_on_render() {
    let mut picker = SessionPicker::new(vec![session(0, 2)]);
    assert!(!picker.reuse_preview(&tiny_cache(42, 0).key));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    draw_preview(&mut picker, &mut terminal);
    let key = picker.preview_cache.as_ref().unwrap().key.clone();
    assert!(picker.reuse_preview(&key));
    picker.preview_cache = None;
    draw_preview(&mut picker, &mut terminal);
    assert!(picker.preview_cache.as_ref().unwrap().key == key);
}

#[test]
fn query_edits_reuse_transcript_messages_and_refresh_jump_target() {
    let mut picker = SessionPicker::new(vec![session(0, 2)]);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    draw_preview(&mut picker, &mut terminal);
    let cache = picker.preview_cache.as_ref().unwrap();
    let messages = cache.messages.as_ptr();
    let mut key = cache.key.clone();
    key.search_query = "resume".into();
    assert!(picker.reuse_preview(&key));
    let cache = picker.preview_cache.as_ref().unwrap();
    assert_eq!(cache.messages.as_ptr(), messages);
    assert_eq!(cache.key.search_query, "resume");
    assert!(cache.first_match_line.is_some());
    key.search_query = "zzzzqqqq".into();
    assert!(picker.reuse_preview(&key));
    let cache = picker.preview_cache.as_ref().unwrap();
    assert_eq!(cache.messages.as_ptr(), messages);
    assert!(cache.first_match_line.is_none());
}

fn tiny_cache(id: u64, bytes: usize) -> PreviewRenderCache {
    PreviewRenderCache {
        key: PreviewCacheKey {
            content_hash: id,
            inner_width: 80,
            inner_height: 24,
            diff_mode: crate::config::DiffDisplayMode::Off,
            search_query: String::new(),
        },
        messages: Vec::new(),
        wrapped_lines: vec![Line::from("x".repeat(bytes))],
        image_regions: Vec::new(),
        user_prompt_markers: Vec::new(),
        show_scrollbar: false,
        first_match_line: None,
    }
}

#[test]
fn retained_previews_have_byte_and_entry_bounds_and_evict_lru() {
    use performance::{RETAINED_PREVIEW_BYTES, RETAINED_PREVIEW_ENTRIES};
    let mut picker = SessionPicker::new(vec![session(0, 1)]);
    for id in 0..30 {
        picker.install_preview(tiny_cache(id, 100));
        assert!(picker.preview_reuse.retained_entries() <= RETAINED_PREVIEW_ENTRIES);
        assert!(picker.preview_reuse.retained_bytes() <= RETAINED_PREVIEW_BYTES);
    }
    assert!(!picker.reuse_preview(&tiny_cache(0, 0).key));
    assert!(picker.reuse_preview(&tiny_cache(28, 0).key));
    assert!(picker.reuse_preview(&tiny_cache(29, 0).key));
    assert_eq!(
        picker.preview_reuse.retained_bytes(),
        RETAINED_PREVIEW_ENTRIES * tiny_cache(1, 100).estimated_bytes()
    );
    for id in 30..40 {
        picker.install_preview(tiny_cache(id, 5 * 1024 * 1024));
        assert!(picker.preview_reuse.retained_bytes() <= RETAINED_PREVIEW_BYTES);
    }
    assert_eq!(
        picker.preview_reuse.retained_bytes(),
        3 * tiny_cache(1, 5 * 1024 * 1024).estimated_bytes()
    );
    picker.install_preview(tiny_cache(100, RETAINED_PREVIEW_BYTES + 1));
    picker.install_preview(tiny_cache(101, 100));
    assert!(
        !picker.reuse_preview(&tiny_cache(100, 0).key),
        "oversized active previews must not be retained"
    );
    let profile = picker.debug_memory_profile();
    assert_eq!(
        profile["retained_preview_bytes"].as_u64().unwrap() as usize,
        picker.preview_reuse.retained_bytes()
    );
}

#[path = "list_layout_tests.rs"]
mod list_layout_tests;
