// Purpose: Exercise relative event scheduling, final replies after tools and image placement across panes.
// Invariants: Render classic images in isolation and keep each image within its own pane.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay/tests.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: image [test]
// ├── external: ratatui [test]
// ├── external: regex [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::schedule_replay_events;
use crate::replay::{ReplayEvent, TimelineEvent, TimelineEventKind};

#[test]
fn swarm_replay_composes_classic_images_into_distinct_panes() {
    const CHILD: &str = "JCODE_TEST_SWARM_REPLAY_CLASSIC_CHILD";
    if jcode_env::var_os(CHILD).is_none() {
        // The renderer dependency is not cfg(test), so exercise its actual
        // Zellij detection in a child process rather than changing this
        // test runner's process-wide environment or global picker.
        let home = tempfile::tempdir().unwrap();
        let test_name = std::thread::current()
            .name()
            .expect("named test thread")
            .to_owned();
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args(["--exact", &test_name, "--nocapture"])
            .env(CHILD, "1")
            .env("JCODE_HOME", home.path())
            .env("ZELLIJ", "1")
            .env("TERM", "xterm-kitty")
            .env("JCODE_ZELLIJ_KITTY_IMAGES", "1")
            .env_remove("HERDR_ENV")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated swarm replay regression failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("SWARM_CLASSIC_REPLAY_VERIFIED"),
            "isolated test did not execute the replay assertions"
        );
        return;
    }

    use super::{
        Buffer, DisplayMessage, PaneReplayInput, SwarmReplayPane, draw_swarm_replay_frame,
    };
    use ratatui::{
        Terminal,
        backend::{Backend, CrosstermBackend, TestBackend},
        layout::Rect,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    jcode_tui_mermaid::force_test_kitty_picker();
    let temporary = tempfile::tempdir().unwrap();
    let image_path = temporary.path().join("synthetic.png");
    image::RgbaImage::from_pixel(80, 80, image::Rgba([20, 120, 220, 255]))
        .save(&image_path)
        .unwrap();
    let hash = jcode_tui_mermaid::register_external_image(&image_path, 80, 80);
    let mut panes: Vec<_> = (0..2)
        .map(|index| {
            let session = crate::session::Session::create_with_id(
                format!("synthetic_replay_image_{index}"),
                None,
                None,
            );
            let mut pane = SwarmReplayPane::new(
                PaneReplayInput {
                    session,
                    timeline: vec![],
                },
                Some(false),
            );
            pane.app.diagram_mode = crate::config::DiagramDisplayMode::None;
            pane.app.push_display_message(DisplayMessage {
                role: "assistant".to_string(),
                content: jcode_tui_mermaid::image_widget_placeholder_markdown(hash),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
            pane
        })
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    let mut previous = Buffer::empty(Rect::new(0, 0, 160, 50));
    let placement = regex::Regex::new("\x1b\\[(\\d+);(\\d+)H\x1b_Ga=p,").unwrap();
    for frame_index in 0..2 {
        let composed = terminal
            .draw(|frame| draw_swarm_replay_frame(frame, &mut panes, 0.0))
            .unwrap()
            .buffer
            .clone();
        let mut wire = Vec::new();
        CrosstermBackend::new(&mut wire)
            .draw(previous.diff(&composed).into_iter())
            .unwrap();
        let wire = String::from_utf8(wire).unwrap();
        let positions: Vec<_> = placement
            .captures_iter(&wire)
            .map(|capture| {
                (
                    capture[1].parse::<u16>().unwrap(),
                    capture[2].parse::<u16>().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            positions.len(),
            2,
            "both replay panes must retain their image placement"
        );
        assert!(
            positions[0].1 <= 80,
            "first placement must stay in the left pane"
        );
        assert!(
            positions[1].1 > 80,
            "second placement must translate into the right pane"
        );
        assert_eq!(positions[0].0, positions[1].0);
        assert!(!wire.contains("jcode-image="));
        assert!(!wire.contains("U=1"));
        if frame_index != 0 {
            assert!(
                !wire.contains("a=t,"),
                "unchanged replay panes must reuse uploaded pixels"
            );
            assert_eq!(wire.matches("a=d,d=i,").count(), 2);
            assert!(wire.rfind("a=d,d=i,").unwrap() < wire.find("a=p,").unwrap());
        }
        previous = composed;
    }
    drop(panes);
    jcode_tui_mermaid::clear_image_state();
    let _ = jcode_tui_mermaid::take_terminal_image_cleanup_payload();
    println!("SWARM_CLASSIC_REPLAY_VERIFIED");
}

#[test]
fn schedule_replay_events_accumulates_relative_delays() {
    let timeline = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::UserMessage {
                text: "hi".to_string(),
            },
        },
        TimelineEvent {
            t: 250,
            kind: TimelineEventKind::Thinking { duration: 250 },
        },
        TimelineEvent {
            t: 500,
            kind: TimelineEventKind::StreamText {
                text: "there".to_string(),
                speed: 80,
            },
        },
    ];

    let scheduled = schedule_replay_events(&timeline);
    assert_eq!(scheduled.len(), 4);
    assert_eq!(scheduled[0].0, 0.0);
    assert_eq!(scheduled[1].0, 250.0);
    assert_eq!(scheduled[2].0, 500.0);
    assert!(scheduled[3].0 > scheduled[2].0);
    assert!(matches!(scheduled[0].1, ReplayEvent::UserMessage { .. }));
    assert!(matches!(scheduled[1].1, ReplayEvent::StartProcessing));
    assert!(matches!(scheduled[2].1, ReplayEvent::Server(_)));
    assert!(matches!(scheduled[3].1, ReplayEvent::Server(_)));
}

#[test]
fn final_reply_after_tool_rounds_is_committed() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let t = |t, kind| TimelineEvent { t, kind };
    let timeline = vec![
        t(0, TimelineEventKind::UserMessage { text: "go".into() }),
        t(10, TimelineEventKind::Thinking { duration: 1 }),
        t(
            20,
            TimelineEventKind::ToolStart {
                name: "bash".into(),
                input: serde_json::json!({}),
            },
        ),
        t(
            30,
            TimelineEventKind::ToolDone {
                name: "bash".into(),
                output: "ok".into(),
                is_error: false,
            },
        ),
        t(40, TimelineEventKind::Thinking { duration: 1 }),
        t(
            50,
            TimelineEventKind::StreamText {
                text: "FINAL REPLY".into(),
                speed: 80,
            },
        ),
        t(60, TimelineEventKind::Done),
    ];
    let mut app = super::App::new_for_replay_silent(crate::session::Session::create(None, None));
    let mut remote = super::ReplayRemoteState::default();
    let mut turn = 0;
    for (_, event) in crate::replay::timeline_to_replay_events(&timeline) {
        super::apply_replay_event(&mut app, &mut remote, &event, &mut turn, None);
    }
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.contains("FINAL REPLY")),
        "final reply missing from replay transcript"
    );
}
