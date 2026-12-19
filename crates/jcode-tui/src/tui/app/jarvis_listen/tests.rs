// Purpose: Exercise always-listening turn limits, deferred spoken cues, caption bounds and scoring, chat context and failure retry.
// Invariants: Captions stay bounded and terminal safe, only matching finals release playback, and a hard error keeps its cause and turn history on retry.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-messages/src/jarvis.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn optional_turn_limit_applies_only_to_new_requests() {
    let turns = VecDeque::from([Instant::now() - Duration::from_secs(3500)]);
    assert_eq!(turn_retry_after(&turns, 0, false), None);
    assert_eq!(turn_retry_after(&turns, 2, false), None);
    assert_eq!(turn_retry_after(&turns, 1, true), None);
    let delay = turn_retry_after(&turns, 1, false).unwrap();
    assert!((99..=100).contains(&delay.as_secs()));
}

#[test]
fn spoken_cue_waits_for_final_and_yields_to_ready_reply() {
    let mut playback = DeferredPlayback::default();
    playback.trigger(1, r#"{"still_speaking":true,"trigger":"open"}"#);
    playback.prepare_spoken_cue();
    assert!(playback.speech.is_none());
    playback.finalize(1, "open it");
    playback.prepare_spoken_cue();
    assert_eq!(playback.speech.take().unwrap().0, "On it");
    playback.prepare_spoken_cue();
    assert!(playback.speech.is_none());
    playback.trigger(2, "finished request");
    playback.speech = Some(("Already done".into(), Instant::now()));
    playback.prepare_spoken_cue();
    assert_eq!(playback.speech.take().unwrap().0, "Already done");
    assert!(!playback.ding);
}

#[test]
fn deferred_playback_typed_reply_survives_capture_failure() {
    let mut listener = AlwaysListening::default();
    listener.defer_speech("typed reply".into());
    listener.capture_failure(None);
    assert_eq!(listener.playback.speech.as_ref().unwrap().0, "typed reply");
}

#[test]
fn deferred_playback_only_matching_final_releases_or_revises() {
    let mut listener = AlwaysListening::default();
    let partial = r#"{"trigger":"open it","still_speaking":true}"#;
    listener.playback.trigger(5, partial);
    assert!(!listener.playback.ding, "no cue while still speaking");
    listener.defer_speech("opening".into());
    listener.playback.finalize(4, "different turn");
    assert!(!listener.playback.ding);
    assert!(listener.playback.partial.is_some() && listener.playback.speech.is_some());
    listener.playback.finalize(5, "open it tomorrow");
    assert!(listener.playback.ding, "cue plays once speech ends");
    assert!(listener.playback.partial.is_none() && listener.playback.speech.is_none());
    listener.playback.trigger(6, partial);
    listener.defer_speech("opening now".into());
    listener.playback.finalize(6, "open it");
    assert!(listener.playback.partial.is_none() && listener.playback.speech.is_some());
    listener.detach();
    assert!(!listener.playback.ding && listener.playback.speech.is_none());
}

#[test]
fn caption_is_bounded_terminal_safe_and_never_queued() {
    let mut listener = AlwaysListening::default();
    listener.update_caption(1, "\x1b[31mhello\x1b[0m\nworld\0\u{202e}");
    assert_eq!(
        listener.captions.front().map(|r| r.text.as_str()),
        Some("hello world")
    );
    listener.update_caption(2, &"界".repeat(500));
    assert_eq!(listener.captions.back().unwrap().text.chars().count(), 160);
    assert!(listener.dispatch.pop().is_none());
    listener.detach();
    assert!(listener.captions.is_empty());
}

#[test]
fn final_caption_revises_only_matching_visible_row() {
    let mut listener = AlwaysListening::default();
    listener.update_caption(1, "turn");
    listener.score_caption(1, 0.98, true);
    listener.update_caption(2, "ambient");
    listener.update_caption(1, "turn off");
    listener.finalize_caption(9, "dropped");
    listener.finalize_caption(1, "turn on");
    listener.finalize_caption(1, "turn on");
    assert_eq!(listener.captions.len(), 2);
    assert_eq!(listener.captions[0].text, "turn on");
    assert_eq!(listener.captions[0].score, Some((0.98, true)));
    assert_eq!(listener.captions[1].text, "ambient");
}

#[test]
fn caption_scores_follow_ids_not_repeated_text_or_position() {
    let mut listener = AlwaysListening::default();
    for id in 1..=5 {
        listener.update_caption(id, "again");
    }
    assert!(!listener.score_caption(1, 0.99, true));
    assert!(listener.score_caption(4, 0.99, true));
    assert!(listener.score_caption(2, 0.25, false));
    let scores: Vec<_> = listener.captions.iter().map(|r| r.score).collect();
    assert_eq!(
        scores,
        [Some((0.25, false)), None, Some((0.99, true)), None]
    );
}

#[test]
fn context_only_includes_visible_dialogue_and_unwraps_voice() {
    let rows = [
        DisplayMessage::system("secret"),
        DisplayMessage::jarvis_user(
            r#"{"background_transcript":["private"],"trigger":"question"}"#,
        ),
        DisplayMessage::assistant(format!(
            "{}\nreply",
            jcode_tui_markdown::reasoning_line_markup("secret")
        )),
    ];
    assert_eq!(
        recent_chat(&rows),
        vec![
            ("user".into(), "question".into()),
            ("assistant".into(), "reply".into())
        ]
    );
}

#[test]
fn hard_error_explains_deliberate_voice_retry_without_replaying_or_resetting_turns() {
    let mut app = super::super::tests::create_test_app();
    let listener = &mut app.jarvis_listener;
    listener.initialized = true;
    listener.turns.push_back(Instant::now());
    listener.update_caption(7, "private caption");
    listener.playback.trigger(7, "private caption");
    let notice = listener
        .capture_failure(Some(&jcode_voice::VoiceError::NariCreditsExhausted))
        .unwrap();
    assert!(notice.contains("Add credits") && notice.contains("/voice"));
    assert!(!notice.contains("private"));
    assert!(listener.failed && listener.initialized);
    assert!(listener.capture_failure(None).is_none()); // subsequent Stopped must not mask the cause
    app.toggle_always_listening();
    assert!(app.status_notice.as_ref().unwrap().0.contains("Retrying"));
    let listener = &app.jarvis_listener;
    assert!(!listener.initialized && !listener.failed);
    assert_eq!(listener.turns.len(), 1);
    assert!(listener.captions.is_empty() && !listener.playback.ding);
}

#[test]
fn trigger_expires_without_overriding_pause_or_failure() {
    let now = Instant::now();
    let mut listener = AlwaysListening::default();
    listener.triggered_at = Some(now);
    listener.state = Some(VoiceState::Listening);
    assert_eq!(listener.indicator_state(false, true, now), "triggered");
    assert_eq!(listener.indicator_state(true, false, now), "paused");
    assert_eq!(
        listener.indicator_state(false, false, now + Duration::from_secs(3)),
        "listening"
    );
    listener.failed = true;
    assert_eq!(listener.indicator_state(true, false, now), "error");
}
