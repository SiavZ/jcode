// Purpose: Check receipts, prices and scrolling of the replay dashboard when it rebuilds from a file.
// Invariants: Replacements are not priced again and replay writes no usage.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay_snapshot_tests.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-app-core/src/replay/export.rs
// ├── crates/jcode-app-core/src/replay/loading.rs
// ├── crates/jcode-protocol/src/usage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/replay_live.rs
// ├── crates/jcode-tui/src/tui/app/replay_snapshot_tests/dashboard_refresh.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_header_helpers_01.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::tui::TuiState;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};

fn snapshot() -> Value {
    json!({
        "id": "dashboard_replay_test", "runtime": "serverless",
        "created_at": "2026-12-10T10:00:00Z", "updated_at": "2026-12-10T10:01:00Z",
        "messages": [],
        "replay_events": [{"event":"display_message", "role":"system",
            "timestamp":"2026-12-10T10:00:00Z", "content":"No chat messages recorded"}],
        "replay_facts": {"snapshot":true, "background":false, "client_view": {
            "updated_at_unix_s": 30, "header_seen": true, "truncated": false, "actions": [],
            "frame": {"cols":98, "rows":27, "centered":true,
                "header":"scrolled_off", "surface":"model_picker"}
        }}
    })
}

fn screen(app: &App, width: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, app))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

#[tokio::test]
async fn replay_receipts_dashboard_rebuilds_replacements_without_repricing_or_writing_usage() {
    use crate::protocol::UsagePricingStatus;
    let mut file = snapshot();
    file["replay_events"] = json!([]);
    file["model"] = json!("claude-sonnet-4-5");
    file["replay_facts"]["cost_usd"] = json!(99.0);
    file["replay_facts"]["input_tokens"] = json!(9000);
    file["replay_facts"]["live_progress"] = json!({"text":"draft", "output_tokens":3});
    file["messages"] = json!([{
        "id":"a", "role":"assistant", "content":[{"type":"text","text":"first"}],
        "token_usage":{"input_tokens":100, "output_tokens":10, "cache_read_input_tokens":70, "prompt_tokens":170,
                       "metered_cost_nanos":500000000}
    }]);
    let session = serde_json::from_value(file.clone()).unwrap();
    let events =
        crate::replay::timeline_to_replay_events(&crate::replay::export_timeline(&session));
    let mut app = App::new_for_replay_silent(session);
    app.set_replay_facts(serde_json::from_value(file["replay_facts"].clone()).unwrap());
    app.cost.total_cost = 4.0;
    app.remote_total_tokens = Some((700, 100));
    app.token_accounting.total_input_tokens = 500;
    app.token_accounting.total_output_tokens = 300;
    render(&mut app, events);
    assert_eq!(app.cost.total_cost, 0.5);
    assert_eq!(app.token_accounting.total_input_tokens, 100);
    assert_eq!(app.token_accounting.total_output_tokens, 10);
    assert_eq!(app.token_accounting.total_cache_read_tokens, 70);
    assert_eq!(app.streaming_tokens(), (0, 3));
    assert_eq!(app.current_stream_context_tokens(), None);
    assert_eq!(app.observed_session_tokens(), (170, 10));
    assert_eq!(app.cost.remote_call.prompt_tokens, None);
    assert!(!app.cost.tokens_partial());
    assert!(app.cost.remote_call.usage.is_empty());
    assert_eq!(app.cost.remote_call.pricing, None);
    assert_eq!(app.replay_facts().unwrap().cost_usd, Some(99.0));

    let path = tempfile::NamedTempFile::new().unwrap();
    let replace = |app: &mut App, file: &Value| {
        let bytes = serde_json::to_vec(file).unwrap();
        std::fs::write(path.path(), &bytes).unwrap();
        assert!(refresh(app, path.path()));
        assert_eq!(std::fs::read(path.path()).unwrap(), bytes);
        assert!(app.session.messages.is_empty());
    };
    file["replay_facts"]["live_progress"]["input_tokens"] = json!(32);
    replace(&mut app, &file);
    assert_eq!(app.streaming_tokens(), (32, 3));
    assert_eq!(app.cost.remote_call.prompt_tokens, None);
    assert_eq!(app.observed_session_tokens(), (170, 10));
    assert!(!app.cost.tokens_partial());
    assert_eq!(app.cost.total_cost, 0.5);

    file["replay_facts"]["live_progress"] = json!({"text":"pending"});
    replace(&mut app, &file);
    assert_eq!(app.streaming_tokens(), (0, 0));
    assert_eq!(app.info_widget_data().observed_context_tokens, None);
    assert!(app.cost.remote_call.usage.is_empty());
    assert_eq!(app.observed_session_tokens(), (170, 10));
    assert_eq!(app.cost.total_cost, 0.5);

    file["replay_facts"]["live_progress"] = Value::Null;
    file["messages"].as_array_mut().unwrap().push(json!({
        "id":"b", "role":"assistant", "content":[{"type":"text","text":"finished"}],
        "token_usage":{"input_tokens":7, "output_tokens":4, "metered_cost_nanos":125000000}
    }));
    for _ in 0..2 {
        replace(&mut app, &file);
        assert_eq!(app.cost.total_cost, 0.625);
        assert_eq!(app.token_accounting.total_input_tokens, 107);
        assert_eq!(app.token_accounting.total_output_tokens, 14);
        assert!(app.cost.priced && app.cost.price_available());
        assert_eq!(app.observed_session_tokens(), (177, 14));
        assert!(!app.cost.tokens_partial());
    }

    file["messages"][0]["token_usage"]["prompt_tokens"] = Value::Null;
    replace(&mut app, &file);
    assert_eq!(app.observed_session_tokens(), (107, 14));
    assert!(app.cost.tokens_partial());
    assert!(
        app.cost.price_available(),
        "known price is independent of prompt coverage"
    );

    file["messages"][0]["token_usage"] =
        json!({"input_tokens":0, "output_tokens":2, "partial":true});
    replace(&mut app, &file);
    assert_eq!(app.observed_session_tokens(), (7, 6));
    assert_eq!(app.cost.total_cost, 0.125);
    assert!(app.cost.tokens_partial() && !app.cost.price_available());

    file["messages"][0]["token_usage"] = Value::Null;
    replace(&mut app, &file);
    assert_eq!(app.cost.total_cost, 0.125);
    assert_eq!(app.token_accounting.total_input_tokens, 7);
    assert_eq!(app.token_accounting.total_output_tokens, 4);
    assert_eq!(app.token_accounting.total_cache_read_tokens, 0);
    assert!(
        app.cost.incomplete,
        "missing counters are not a free request"
    );
    assert!(app.cost.tokens_partial());

    file["messages"].as_array_mut().unwrap().truncate(1);
    replace(&mut app, &file);
    assert_eq!(app.streaming_tokens(), (0, 0));
    assert!(app.cost.remote_call.usage.is_empty());
    assert!(!app.cost.priced && app.cost.tokens_partial());

    file["messages"][0]["token_usage"] =
        json!({"input_tokens":0, "output_tokens":0, "metered_cost_nanos":0});
    replace(&mut app, &file);
    assert_eq!(app.cost.total_cost, 0.0);
    assert_eq!(
        app.cost.remote_call.pricing,
        Some(UsagePricingStatus::Metered { nanos: 0 })
    );
    assert!(app.cost.priced && app.cost.price_available());
    assert_eq!(app.token_accounting.total_input_tokens, 0);
    assert_eq!(app.token_accounting.total_output_tokens, 0);
    file["messages"][0]["token_usage"] = json!({"input_tokens":200,"output_tokens":20,
        "prompt_tokens":200, "response_only":true, "metered_cost_nanos":123});
    replace(&mut app, &file);
    assert_eq!(app.response_api_value(), Some(123.0 / 1e9));
    assert_eq!(app.cost.total_cost, 0.0);
    assert!(app.cost.tokens_partial() && !app.cost.price_available());
    assert_eq!(app.observed_session_tokens(), (200, 20));
    file["messages"][0]["token_usage"]["unpriced"] = json!(true);
    replace(&mut app, &file);
    assert_eq!(app.response_api_value(), None);
    assert_eq!(
        app.cost.remote_call.pricing,
        Some(UsagePricingStatus::Unpriced)
    );
}

#[tokio::test]
async fn replay_receipts_omitted_response_preserves_real_prices_in_timed_and_live_replay() {
    use super::super::{PaneReplayInput, SwarmReplayPane};

    let mut file = snapshot();
    file["replay_events"] = json!([]);
    file["omitted_response_after"] = json!(["result"]);
    file["messages"] = json!([
        {"id":"tool", "role":"assistant", "content":[
            {"type":"tool_use", "id":"t", "name":"read", "input":{}}
        ], "token_usage":{"input_tokens":10, "output_tokens":1, "metered_cost_nanos":125000000}},
        {"id":"result", "role":"user", "content":[
            {"type":"tool_result", "tool_use_id":"t", "content":"ok"}
        ]},
        {"id":"answer", "role":"assistant", "content":[{"type":"text", "text":"recovered"}],
         "token_usage":{"input_tokens":20, "output_tokens":2, "metered_cost_nanos":250000000}}
    ]);
    let session = serde_json::from_value(file.clone()).unwrap();
    let timeline = crate::replay::export_timeline(&session);
    let mut pane = SwarmReplayPane::new(PaneReplayInput { session, timeline }, None);
    let gap_at = pane
        .event_schedule
        .iter()
        .find_map(|(at, event)| match event {
            ReplayEvent::StartProcessing {
                usage_unavailable: true,
            } => Some(*at),
            _ => None,
        })
        .unwrap();
    pane.advance_to(gap_at - 1.0);
    assert_eq!(pane.app.cost.total_cost, 0.125);
    assert!(pane.app.cost.price_available() && !pane.app.cost.tokens_partial());
    pane.advance_to(pane.total_duration_ms());
    let check = |app: &mut App| {
        assert!(app.cost.tokens_partial() && !app.cost.price_available());
        assert_eq!(app.observed_session_tokens(), (30, 3));
        assert_eq!(app.cost.total_cost, 0.375);
        assert_eq!(app.response_api_value(), Some(0.25));
        assert!(app.session.messages.is_empty());
        assert_eq!(
            app.display_messages()
                .iter()
                .filter(|m| m.content == "recovered")
                .count(),
            1
        );
    };
    check(&mut pane.app);

    let path = tempfile::NamedTempFile::new().unwrap();
    let mut pending = file.clone();
    pending["messages"].as_array_mut().unwrap().truncate(2);
    pending["replay_facts"]["live_progress"] = json!({"text":"draft", "output_tokens":4});
    std::fs::write(path.path(), pending.to_string()).unwrap();
    assert!(refresh(&mut pane.app, path.path()));
    assert!(pane.app.cost.tokens_partial() && !pane.app.cost.price_available());
    assert_eq!(pane.app.observed_session_tokens(), (10, 1));
    assert_eq!(pane.app.cost.total_cost, 0.125);
    assert_eq!(pane.app.response_api_value(), None);
    std::fs::write(path.path(), file.to_string()).unwrap();
    for _ in 0..2 {
        assert!(refresh(&mut pane.app, path.path()));
        check(&mut pane.app);
    }
}

#[tokio::test]
async fn dashboard_opens_at_the_session_router_and_can_follow_the_tail() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let mut file = snapshot();
    file["id"] = json!("session_fox_1800000000000");
    file["model"] = json!("gpt-6.3-astra");
    file["provider_key"] = json!("openai");
    file["working_dir"] = json!("/selected/项目");
    file["replay_facts"]["startup"] = json!({
        "host":"runtime.example.org", "client_version":"v1.2.3", "runtime_version":"v1.2.4",
        "monthly_used_pct": 27, "source":"served", "accounts":[
            {"provider":"openai","method":"oauth","active":true},
            {"provider":"openai","method":"oauth"},
            {"provider":"anthropic","method":"api_key"}
        ]
    });
    file["messages"] = json!([{"id":"msg_00000","role":"user",
        "content":[{"type":"text","text":format!("{}tail of chat", "line\n".repeat(50))}]}]);
    let session = serde_json::from_value(file.clone()).unwrap();
    let mut events =
        crate::replay::timeline_to_replay_events(&crate::replay::export_timeline(&session));
    let mut app = App::new_for_replay_silent(session);
    let facts = || serde_json::from_value(file["replay_facts"].clone()).unwrap();
    app.set_replay_facts(facts());
    start(&mut app, &mut events);
    let press = |app: &mut App, code| {
        super::super::handle_replay_input(
            app,
            Event::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            true,
            &mut false,
            &mut 1.0,
            &mut None,
        );
    };
    let opening = screen(&app, 132);
    for part in [
        "jcode · replay",
        "server: Serverless",
        "v1.2.4",
        "client: Fox",
        "v1.2.3",
        "oauth:openai · GPT-6.3 Astra",
        "Account router",
        "serverless runtime.example.org",
        "month",
        "73% left",
        "> ☁ openai",
        "OAuth #1",
        "OAuth #2",
        "anthropic API key",
        "/selected/项",
        "Read-only replay",
        "End: latest",
    ] {
        assert!(opening.contains(part), "missing {part}: {opening}");
    }
    assert!(!opening.contains("tail of chat"), "{opening}");
    assert!(!opening.contains("/model to switch"), "{opening}");
    assert_eq!(opening.matches("Account router").count(), 1);
    assert!(
        app.display_messages()
            .iter()
            .all(|msg| !msg.content.contains("Account router"))
    );
    press(&mut app, KeyCode::End);
    assert!(!app.auto_scroll_paused);
    let tail = screen(&app, 132);
    assert!(
        tail.contains("tail of chat") && !tail.contains("Account router"),
        "{tail}"
    );
    press(&mut app, KeyCode::Home);
    assert!(app.auto_scroll_paused);
    assert!(screen(&app, 132).contains("Account router"));

    for width in [0, 1, 2, 12, 22, 40, 80, 120] {
        let (primary, secondary) = crate::tui::ui::header::build_header_sections(&app, width);
        assert_eq!(primary.len() + secondary.len(), 11);
        for line in primary.into_iter().chain(secondary) {
            let budget = usize::from(width.saturating_sub(1));
            assert!(line.width() <= budget, "{width}: {line:?}");
        }
    }

    // An unrelated vault slot is not evidence of the active credential.
    file["replay_facts"]["startup"] = json!({"source":"vault", "accounts":[
        {"provider":"gemini", "active":true}]});
    let path = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(path.path(), file.to_string()).unwrap();
    assert!(refresh(&mut app, path.path()));
    let updated = screen(&app, 132);
    assert!(
        updated.contains("current serverless vault") && updated.contains("☁ gemini"),
        "{updated}"
    );
    assert!(
        !updated.contains("> ☁")
            && !updated.contains("oauth:openai")
            && !updated.contains("v1.2.4"),
        "{updated}"
    );
}

#[path = "replay_snapshot_tests/dashboard_refresh.rs"]
mod dashboard_refresh;
