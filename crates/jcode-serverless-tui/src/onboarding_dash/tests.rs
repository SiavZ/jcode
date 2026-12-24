// Purpose: Test the people list, filters, timeline navigation and text dumps.
// Invariants: Enter opens the latest onboarding session of the selected person.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/onboarding_dash/tests.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/onboarding_dash.rs
// └── external: crossterm [test]
use super::*;

fn demo_state() -> DashboardState {
    DashboardState {
        notice: None,
        gateway_url: "http://demo".into(),
        demo: true,
        snapshot: Some(Snapshot::prepare(demo_snapshot())),
        ..Default::default()
    }
}

fn press(view: &mut View, code: KeyCode) {
    let mut refresh = false;
    assert!(on_key(view, code, KeyModifiers::NONE, &mut refresh));
}

#[test]
fn onboarding_dump_shows_people_and_timeline() {
    let out = dump(&View::default(), &demo_state(), 140, 20).unwrap();
    assert!(out.contains("Jcode Onboarding"), "{out}");
    assert!(out.contains("STUCK"), "{out}");
    assert!(out.contains("409 Conflict"), "{out}");
}

#[test]
fn activation_is_not_a_percentage_without_people() {
    let mut raw = demo_snapshot();
    raw.onboarding.clear();
    let state = DashboardState {
        snapshot: Some(Snapshot::prepare(raw)),
        ..demo_state()
    };
    let out = dump(&View::default(), &state, 140, 20).unwrap();
    assert!(out.contains("activation n/a"), "{out}");
    assert!(!out.contains('%'), "{out}");
}

#[test]
fn enter_targets_latest_onboarding_session_and_filters_apply() {
    let state = demo_state();
    let snap = state.snapshot.as_ref().unwrap();
    let mut view = View::default();
    assert_eq!(
        selected_session(snap, &view),
        Some(("jeremy".into(), "sess_previous".into()))
    );
    for _ in 0..3 {
        press(&mut view, KeyCode::Char('l'));
    }
    assert_eq!(FILTERS[view.tabs[0]], "Done");
    assert_eq!(selected_session(snap, &view), None);
}

#[test]
fn timeline_enter_opens_the_highlighted_earlier_session_without_clipping_its_id() {
    let mut state = demo_state();
    let earlier = "sess_1234567890界尾";
    let mut raw = demo_snapshot();
    let events = &mut raw.onboarding[0].events;
    events.insert(
        1,
        OnboardingEvent {
            at_unix_s: events[0].at_unix_s + 1,
            kind: "submitted".into(),
            session_id: Some(earlier.into()),
            detail: String::new(),
        },
    );
    state.snapshot = Some(Snapshot::prepare(raw));
    let snap = state.snapshot.as_ref().unwrap();
    let mut view = View::default();
    press(&mut view, KeyCode::Tab);
    press(&mut view, KeyCode::Char('j'));
    // Only one event fits. The clipped label and full Enter target must agree.
    let out = dump(&view, &state, 82, 11).unwrap();
    assert!(
        out.lines()
            .any(|l| l.contains('›') && l.contains("sess_1234567890…")),
        "{out}"
    );
    assert_eq!(
        selected_session(snap, &view),
        Some(("jeremy".into(), earlier.into()))
    );

    press(&mut view, KeyCode::BackTab);
    assert_eq!(
        selected_session(snap, &view),
        Some(("jeremy".into(), "sess_previous".into()))
    );
    assert!(!dump(&view, &state, 120, 20).unwrap().contains('›'));
}

#[test]
fn timeline_enter_never_falls_back_from_a_sessionless_event() {
    let state = demo_state();
    let snap = state.snapshot.as_ref().unwrap();
    let mut view = View::default();
    press(&mut view, KeyCode::Tab);
    press(&mut view, KeyCode::Down);
    assert_eq!(selected_session(snap, &view), None);
    let out = dump(&view, &state, 120, 20).unwrap();
    assert!(
        out.lines()
            .any(|l| l.contains('›') && l.contains("grant") && l.contains("no session")),
        "{out}"
    );
    press(&mut view, KeyCode::Up);
    assert_eq!(
        selected_session(snap, &view),
        Some(("jeremy".into(), "sess_previous".into()))
    );
}

#[test]
fn people_prefers_chat_but_timeline_can_still_open_a_background_failure() {
    let mut state = demo_state();
    let worker = "sess_36d9194d-afa5-418a-be7d-37527c27aa59";
    let mut raw = demo_snapshot();
    let events = &mut raw.onboarding[0].events;
    for (kind, detail) in [
        (
            "submitted",
            "openai · **User:** <system-reminder> # Session Context Date: private",
        ),
        ("failed", "409 Conflict: cooling down"),
    ] {
        events.push(OnboardingEvent {
            session_id: Some(worker.into()),
            at_unix_s: now_unix_s(),
            kind: kind.into(),
            detail: detail.into(),
        });
    }
    state.snapshot = Some(Snapshot::prepare(raw));
    let snap = state.snapshot.as_ref().unwrap();
    let mut view = View::default();
    assert_eq!(selected_session(snap, &view).unwrap().1, "sess_previous");
    press(&mut view, KeyCode::Tab);
    assert_eq!(selected_session(snap, &view).unwrap().1, worker);
    let timeline = dump(&view, &state, 200, 20).unwrap();
    let compact = onboarding_lines(snap, now_unix_s(), 200, 20)
        .iter()
        .map(ToString::to_string)
        .collect::<String>();
    for text in [timeline, compact] {
        assert!(text.contains("Background") && text.contains("BG failed"));
        assert!(!text.contains("**User:**") && !text.contains("private"));
    }
}

#[test]
fn people_can_open_a_display_before_the_first_submission() {
    let mut state = demo_state();
    let mut raw = demo_snapshot();
    let tenant = &mut raw.onboarding[0];
    tenant.onboarding_sessions.clear();
    tenant.events = vec![OnboardingEvent {
        session_id: Some("idle".into()),
        at_unix_s: now_unix_s(),
        kind: "client_view".into(),
        detail: "Client display connected".into(),
    }];
    state.snapshot = Some(Snapshot::prepare(raw));
    let view = View::default();
    assert_eq!(
        selected_session(state.snapshot.as_ref().unwrap(), &view)
            .unwrap()
            .1,
        "idle"
    );
    let text = dump(&view, &state, 160, 20).unwrap();
    assert!(text.contains("Client display reported") && !text.contains("display connected"));
}

#[test]
fn only_people_uses_the_onboarding_session_when_the_timeline_is_empty() {
    let mut snap = demo_snapshot();
    snap.onboarding[0].events.clear();
    let snap = Snapshot::prepare(snap);
    let mut view = View::default();
    assert_eq!(
        selected_session(&snap, &view),
        Some(("jeremy".into(), "sess_previous".into()))
    );
    press(&mut view, KeyCode::Tab);
    assert_eq!(selected_session(&snap, &view), None);
}
