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
            kind: TimelineEventKind::Thinking {
                duration: 250,
                usage_unavailable: false,
            },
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
    assert!(matches!(
        scheduled[1].1,
        ReplayEvent::StartProcessing { .. }
    ));
    assert!(matches!(scheduled[2].1, ReplayEvent::Server(_)));
    assert!(matches!(scheduled[3].1, ReplayEvent::Server(_)));
}

#[tokio::test]
async fn replay_receipts_accumulate_per_round_not_per_turn_or_model() {
    use super::{PaneReplayInput, SwarmReplayPane};
    use serde_json::json;

    let session = serde_json::from_value(json!({
        "id":"timed-replay-receipts", "model":"claude-sonnet-4-5", "provider_key":"anthropic",
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:01:00Z",
        "messages":[
            {"id":"a", "role":"assistant", "content":[
                {"type":"tool_use", "id":"t", "name":"read", "input":{}}
            ], "token_usage":{"input_tokens":1000, "output_tokens":50,
                "cache_read_input_tokens":80, "prompt_tokens":1000, "metered_cost_nanos":125000000}},
            {"id":"r", "role":"user", "content":[
                {"type":"tool_result", "tool_use_id":"t", "content":"ok"}
            ]},
            {"id":"b", "role":"assistant", "content":[{"type":"text", "text":"answer"}],
                "token_usage":{"input_tokens":5, "output_tokens":2, "metered_cost_nanos":250000000}}
        ]
    })).unwrap();
    let timeline = crate::replay::export_timeline(&session);
    let mut pane = SwarmReplayPane::new(PaneReplayInput { session, timeline }, None);
    assert_eq!(pane.app.cost.total_cost, 0.0, "do not preload future usage");
    let first_report = pane
        .event_schedule
        .iter()
        .find(|(_, event)| {
            matches!(
                event,
                ReplayEvent::Server(crate::protocol::ServerEvent::TokenUsage { .. })
            )
        })
        .unwrap()
        .0;
    pane.advance_to(first_report);
    assert_eq!(pane.app.cost.total_cost, 0.125);
    assert_eq!(pane.app.token_accounting.total_input_tokens, 1000);
    pane.advance_to(pane.total_duration_ms());
    let app = &pane.app;
    assert_eq!(app.cost.total_cost, 0.375);
    assert!(app.cost.priced && app.cost.price_available());
    assert_eq!(app.token_accounting.total_input_tokens, 1005);
    assert_eq!(app.token_accounting.total_output_tokens, 52);
    assert_eq!(app.token_accounting.total_cache_read_tokens, 80);
    // This first request's input was inclusive, unlike the final model.
    assert_eq!(app.observed_session_tokens(), (1005, 52));
    assert!(!app.cost.tokens_partial());
    assert_eq!(app.streaming.streaming_cache_read_tokens, None);
    assert!(app.session.messages.is_empty(), "replay is display only");
    assert!(
        app.display_messages()
            .iter()
            .any(|msg| msg.role == "meta" && msg.content.contains("$0.2500"))
    );
}

#[tokio::test]
async fn replay_receipts_edited_timeline_without_thinking_separates_final_reports() {
    let timeline: Vec<TimelineEvent> = serde_json::from_str(
        r#"[
        {"t":0,"event":"token_usage","input":16,"output":8,"metered_cost_nanos":500000000},
        {"t":1,"event":"token_usage","input":3,"output":2,"metered_cost_nanos":125000000},
        {"t":2,"event":"token_usage","input":1,"output":1}
    ]"#,
    )
    .unwrap();
    let mut session = crate::session::Session::create_with_id("edited-replay".into(), None, None);
    session.model = Some("claude-sonnet-4-5".into());
    session.provider_key = Some("anthropic".into());
    let mut app = super::App::new_for_replay_silent(session);
    let mut remote = super::ReplayRemoteState::default();
    let mut turn = 0;
    for (_, event) in crate::replay::timeline_to_replay_events(&timeline) {
        super::apply_replay_event(&mut app, &mut remote, &event, &mut turn, None);
    }
    assert_eq!(app.token_accounting.total_input_tokens, 20);
    assert_eq!(app.token_accounting.total_output_tokens, 11);
    assert_eq!(app.cost.total_cost, 0.625);
    assert!(!app.cost.price_available());
    assert_eq!(app.response_api_value(), None);
}

#[test]
fn final_reply_after_tool_rounds_is_committed() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let t = |t, kind| TimelineEvent { t, kind };
    let timeline = vec![
        t(0, TimelineEventKind::UserMessage { text: "go".into() }),
        t(
            10,
            TimelineEventKind::Thinking {
                duration: 1,
                usage_unavailable: false,
            },
        ),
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
        t(
            40,
            TimelineEventKind::Thinking {
                duration: 1,
                usage_unavailable: false,
            },
        ),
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
