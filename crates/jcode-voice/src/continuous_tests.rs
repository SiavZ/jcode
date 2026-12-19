// Purpose: Check segmentation, failure recovery, speech eligibility and bounded event delivery.
// Invariants: Keep live probes ignored and use synthetic samples, controlled clocks and local fixtures for offline cases.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous_tests.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/segment.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous/tests/events.rs
// ├── crates/jcode-voice/src/continuous/tests/live.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
#[path = "continuous/tests/capture.rs"]
mod capture;
#[path = "continuous/tests/events.rs"]
mod events;
#[path = "continuous/tests/live.rs"]
mod live;
use super::*;
#[test]
fn recovery_is_bounded_and_never_retries_known_permanent_errors() {
    for error in [
        VoiceError::Network,
        VoiceError::Timeout,
        VoiceError::Http(503),
        VoiceError::Http(429),
    ] {
        assert!(recovery_delay(&error, 0) < recovery_delay(&error, 1));
        assert_eq!(
            recovery_delay(&error, usize::MAX),
            Some(Duration::from_secs(60))
        );
    }
    assert_eq!(recovery_delay(&VoiceError::NariRejected, 2), None);
    for error in [
        VoiceError::NariNotConfigured,
        VoiceError::NariCreditsExhausted,
        VoiceError::Http(401),
        VoiceError::Http(402),
        VoiceError::Http(403),
        VoiceError::Http(400),
        VoiceError::Cancelled,
        VoiceError::CaptureFailed,
    ] {
        assert_eq!(recovery_delay(&error, 0), None);
    }
}

#[tokio::test]
async fn rejected_warm_session_never_opens_a_second_connection() {
    for error in [
        VoiceError::NariNotConfigured,
        VoiceError::NariCreditsExhausted,
        VoiceError::NariRejected,
    ] {
        let (expected, result) = capture::rejected_stream(error).await;
        assert_eq!(result, Err(expected));
    }
}

#[test]
fn quiet_window_requires_recent_contiguous_silence() {
    let start = Instant::now();
    let t = |ms| start + Duration::from_millis(ms);
    let mut quiet = capture::recent_silence(start);
    quiet.observe(t(501), false);
    assert!(!quiet.ready(t(501)));
    quiet.observe(t(550), true);
    quiet.observe(t(650), false);
    assert!(!quiet.ready(t(650)));
}

#[cfg(unix)]
#[test]
#[ignore = "Requires synthetic JCODE_TEST_CONTINUOUS_PCM and configured Nari/Jev accounts, no real microphone"]
fn real_continuous_synthetic_audio_produces_one_gated_request() {
    let fixture = jcode_env::var("JCODE_TEST_CONTINUOUS_PCM").unwrap();
    assert!(std::path::Path::new(&fixture).is_file());
    let accepted = live::replay_fixture();
    assert_eq!(
        accepted, 1,
        "Synthetic request must pass actual transcription and intent gating"
    );
}

#[test]
#[ignore = "Uses configured Jev account for three bounded synthetic classifications, no microphone"]
fn live_semantic_gate_accepts_direct_request_and_rejects_ambient() {
    let client = jcode_base::jev::JevClient::for_voice().unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        for (text, expected) in live::direct_cases() {
            let accepted = semantic_gate(
                &client,
                text,
                0.97,
                GateContext::default().state(text, false),
            )
            .await
            .unwrap()
            .unwrap()
            .1;
            println!("synthetic semantic gate accepted={accepted}, expected={expected}");
            assert_eq!(accepted, expected);
        }
    });
}
#[test]
#[ignore = "Bounded synthetic Jev evaluation; uses a configured account, never opens the microphone"]
fn live_semantic_gate_contextual_cases() {
    let cases = live::contextual_cases();
    let client = jcode_base::jev::JevClient::for_voice().unwrap();
    let threshold = ContinuousConfig::default().action_probability;
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        for (name, (earlier, candidate, require_name, expected)) in cases {
            let (score, accepted) =
                live::classify(&client, earlier, &candidate, require_name, threshold).await;
            println!("{name}: {score:.2} expected={expected:?} accepted={accepted}");
            if let Some(expected) = expected {
                assert_eq!(accepted, expected, "{name}: {score}");
            }
        }
    });
}
#[test]
fn rejected_start_never_opens_capture() {
    capture::check_cancelled_start();
    assert!(matches!(
        ContinuousRecording::start_auto(
            Arc::new(AtomicBool::new(false)),
            "",
            "",
            ContinuousConfig::default()
        ),
        Err(VoiceError::NariNotConfigured)
    ));
}

#[cfg(unix)]
#[test]
fn silent_external_capture_has_heartbeat_suppresses_and_stops_without_network() {
    let recording = capture::silent_recorder();
    capture::wait_for_heartbeat(&recording);
    recording.set_suppressed(true);
    assert_eq!(recording.audio_level(), 0.0);
    capture::wait_for_suppression(&recording);
    recording.set_paused(true);
    capture::wait_for_pause(&recording);
    recording.set_paused(false);
    capture::wait_for_resume(&recording);
    recording.set_suppressed(false);
    let stopped = capture::stop_and_drain(&recording);
    assert!(stopped);
}

#[test]
fn gate_response_is_typed_and_fail_closed() {
    for bad in [
        serde_json::json!({}),
        serde_json::json!({"answers":{"directed":{"noul":"1"}}}),
        serde_json::json!({"answers":{"directed":{"noul":1.1}}}),
    ] {
        assert!(gate_answer(&bad, 0.95).is_err());
    }
    events::check_threshold();
    assert!(!ContinuousConfig::default().require_jev);
    assert_eq!(
        directed_transcript("Jarvis open settings", true).as_deref(),
        Some("open settings")
    );
}
#[test]
fn silence_never_segments() {
    let mut s = Segmenter::default();
    for _ in 0..1000 {
        assert!(s.push(&[0; 1600]).is_empty());
    }
    assert!(s.pre.len() <= 4800);
}
#[test]
fn speech_has_preroll_and_trailing_silence() {
    let mut s = Segmenter::default();
    s.push(&[0; 4800]);
    assert!(s.push(&[3000; 16000]).is_empty());
    let out = s.push(&[0; (PAUSE_MS + COMMIT_GRACE_MS) * 16]);
    assert_eq!(out.len(), 1);
    assert!(out[0].len() <= 320000);
    assert!(!s.active);
}
#[test]
fn resumed_speech_cancels_commit_without_opening_another_stream() {
    let mut s = Segmenter::default();
    let transitions = capture::pause_resume(&mut s);
    assert!(matches!(
        transitions.as_slice(),
        [Seg::Start(_), Seg::Pause, Seg::Resume, Seg::Pause]
    ));
    assert!(matches!(
        s.push_stream(&[0; 320]).as_slice(),
        [Seg::Audio(_), Seg::End]
    ));
    assert!(s.push_stream(&[0; 16000]).is_empty());
}
#[tokio::test]
async fn long_network_outage_then_pause_resume_commits_only_fresh_audio() {
    let (url, server) = capture::outage_server().await;
    let cancel = Arc::new(AtomicBool::new(false));
    for failure in 0..capture::OFFLINE_ATTEMPTS {
        let error = capture::fail_during_handshake(&url, cancel.clone()).await;
        assert_eq!(error, VoiceError::Network);
        assert_eq!(
            recovery_delay(&error, failure).unwrap().as_secs(),
            [2, 8, 60][failure.min(2)]
        );
    }
    let job = capture::resume_stream(url, cancel);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), job.unwrap())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        "both halves"
    );
    server.await.unwrap();
}
#[test]
fn brief_noise_is_not_speech() {
    let mut s = Segmenter::default();
    s.push(&[10000; 1600]);
    assert!(s.push(&[0; 16000]).is_empty());
}
#[test]
fn maximum_utterance_is_bounded() {
    let mut s = Segmenter::default();
    let out = s.push(&vec![3000; 400000]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].len(), 320000);
}
#[test]
fn speech_over_steady_background_noise_still_endpoints() {
    let mut s = Segmenter::default();
    let out = capture::speech_over_noise(&mut s);
    assert_eq!(
        out.len(),
        1,
        "utterance must end when speech returns to background noise"
    );
    assert!(!s.active);
}
#[test]
fn brief_noise_spike_during_trailing_silence_does_not_prevent_endpoint() {
    let mut s = Segmenter::default();
    let out = capture::trailing_click(&mut s);
    assert_eq!(
        out.len(),
        1,
        "brief click should not reset trailing silence"
    );
    assert!(!s.active);
}
#[test]
fn reset_utterance_preserves_learned_noise_floor() {
    let mut s = Segmenter::default();
    let _ = s.push(&vec![800i16; 16000 * 3]);
    assert!(!s.active);
    let floor_before = s.noise_floor;
    assert!(floor_before > 0.015);
    s.reset_utterance();
    assert_eq!(s.noise_floor, floor_before);
    assert!(s.push(&vec![800i16; 16000]).is_empty());
    assert!(
        !s.active,
        "background noise must stay idle after TTS/rotation reset"
    );
}
#[test]
fn conservative_gate() {
    assert_eq!(
        directed_transcript("Hey Jev, open settings", true).as_deref(),
        Some("open settings")
    );
    events::check_rejected_phrases();
    assert!(directed_transcript("open settings", false).is_some());
    assert!(directed_transcript("that's interesting", false).is_none());
}
#[test]
fn gate_separates_candidate_history_and_chat() {
    let mut ctx = GateContext::default();
    ctx.chat.push(("assistant".into(), "Which one?".into()));
    for i in 0..20 {
        ctx.remember(i, &i.to_string());
    }
    let trigger = "  The \"second\" one.  ";
    events::check_candidate(&ctx, trigger);
    let payload: serde_json::Value = serde_json::from_str(&ctx.accepted(trigger.into())).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({"background_transcript": (4..20).map(|i| i.to_string()).collect::<Vec<_>>(), "trigger":trigger})
    );
    assert!(ctx.background.is_empty());
    assert_eq!(ctx.chat.len(), 1);
}
#[test]
fn scored_captions_precede_dispatch_and_unscored_speech_stays_background() {
    let mut events = events::queue();
    events.history.reset(Some(true));
    for (id, text, raw) in [
        (1, "ambient", Some(0.943)),
        (2, "unscored", None),
        (3, "request", Some(0.972)),
    ] {
        events::classify(&mut events, id, text, raw);
        assert!(
            matches!(events.queue.pop_front(), Some(ContinuousEvent::Caption { id: n, .. }) if n == id)
        );
        if let Some(p) = raw {
            assert!(
                matches!(events.queue.pop_front(), Some(ContinuousEvent::CaptionScore { id: n, probability, accepted }) if n == id && probability == p && accepted == (id == 3))
            );
        }
        events::check_dispatch(&mut events, id);
        assert!(events.queue.is_empty());
    }
    assert_eq!(events.history.status().1, [3]);
    assert_eq!(
        events.history.clip(3).unwrap(),
        (vec![3, -9], "request".into())
    );
}
#[test]
fn manual_trigger_sends_only_recent_speech() {
    let mut ctx = GateContext::default();
    let now = Instant::now();
    assert!(ctx.manual(now).is_none(), "nothing heard");
    ctx.remember_at(
        1,
        "old",
        now - MANUAL_TRIGGER_WINDOW - Duration::from_secs(1),
    );
    ctx.remember_at(2, "first", now - Duration::from_secs(10));
    ctx.remember_at(3, "latest", now);
    let (id, text) = ctx.manual(now).unwrap();
    events::check_recent_payload(id, &text);
    assert!(ctx.manual(now).is_none(), "each utterance is sent once");
    let probe = |ctx: &GateContext| {
        let wire = ctx.state("and the second?", false);
        serde_json::from_str::<serde_json::Value>(wire.as_str().unwrap()).unwrap()
    };
    assert_eq!(probe(&ctx)["recent_acceptance"], true);
    assert_eq!(probe(&ctx)["background_transcript"], serde_json::json!([]));
    assert!(!probe(&ctx).to_string().contains("latest"));
    ctx.last_acceptance = Some(now - MANUAL_TRIGGER_WINDOW - Duration::from_secs(1));
    assert_eq!(probe(&ctx)["recent_acceptance"], false);
    assert_eq!(probe(&GateContext::default())["recent_acceptance"], false);
    events::check_inflight_claim(now);
    for i in 0..20 {
        ctx.remember_at(i, &i.to_string(), now);
    }
    assert_eq!((ctx.background.len(), ctx.heard.len()), (16, 16));
}
#[test]
#[ignore = "Live latency probe: JCODE_TEST_CONTINUOUS_PCM raw 16 kHz s16le, uses Nari and Jev accounts"]
fn live_latency_profile() {
    let samples = live::pcm_samples();
    let key = crate::nari_api_key().unwrap();
    let gate = jcode_base::jev::JevClient::for_voice().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        for round in 0..3 {
            live::profile_round(round, &key, &gate, &samples).await;
        }
    });
}
#[test]
#[ignore = "Live probe: does an idle Nari session survive and stay fast? Uses Nari account"]
fn live_nari_idle_probe() {
    let samples = live::pcm_samples();
    let key = crate::nari_api_key().unwrap();
    let idle = live::idle_intervals();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        for secs in &idle {
            live::idle_round(secs, &key, &samples).await;
        }
    });
}
/// Real-time paced end-to-end latency: speech end to accepted request.
#[cfg(unix)]
#[test]
#[ignore = "Live latency e2e: JCODE_TEST_CONTINUOUS_PCM, Nari/Jev accounts, no real microphone"]
fn live_e2e_latency() {
    let fixture = jcode_env::var("JCODE_TEST_CONTINUOUS_PCM").unwrap();
    let rounds: usize = jcode_env::var("JCODE_TEST_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let warm = jcode_env::var("JCODE_TEST_WARM").map_or(true, |v| v != "0");
    let (recording, marker) = live::paced_recording(&fixture, rounds, warm);
    let seen = live::measure_latency(&recording, &marker, rounds, warm);
    recording.stop();
    let _ = std::fs::remove_file(&marker);
    assert_eq!(seen.len(), rounds);
}
#[test]
fn pending_requests_survive_telemetry_but_not_invalidation() {
    let mut e = events::queue();
    let final_text = |id| ContinuousEvent::Continuation {
        id,
        text: "private".into(),
    };
    events::fill_with_requests(&mut e);
    e.push(final_text(32));
    assert_eq!(
        e.queue.front().unwrap().discard_marker(),
        Some((2, "accepted_discarded"))
    );
    e.clear_pending_speech("suppressed");
    assert!(e.queue.is_empty());
    e.push(ContinuousEvent::Stopped);
    e.push(final_text(9));
    e.clear_pending_speech("stopped");
    assert!(matches!(
        e.queue.pop_front(),
        Some(ContinuousEvent::Stopped)
    ));
    assert!(e.queue.is_empty());
}
#[test]
fn caption_revision_keeps_score_after_row_even_before_poll() {
    let mut e = events::queue();
    events::revise_caption(&mut e);
    assert!(
        matches!(e.queue.pop_front(), Some(ContinuousEvent::Caption { id: 1, text }) if text == "revised")
    );
    assert!(matches!(
        e.queue.pop_front(),
        Some(ContinuousEvent::CaptionScore {
            id: 1,
            accepted: true,
            ..
        })
    ));
    assert!(matches!(
        e.queue.pop_front(),
        Some(ContinuousEvent::Caption { id: 2, .. })
    ));
    assert!(e.queue.is_empty());
}

#[test]
fn bounded_events() {
    let mut e = events::queue();
    events::flood_telemetry(&mut e);
    assert!(e.queue.len() <= 32);
    events::check_coalesced(&e);
}

#[tokio::test(start_paused = true)]
async fn recovery_wake_respects_deadline_and_cancellation() {
    let stopped = AtomicBool::new(false);
    let delay = Duration::from_secs(60);
    capture::check_recovery_timers(&stopped, delay).await;
    let start = tokio::time::Instant::now();
    wait_for_recovery(&stopped, delay, true, std::future::pending())
        .await
        .unwrap();
    assert_eq!(start.elapsed(), delay);
    let (result, ()) = tokio::join!(
        wait_for_recovery(&stopped, delay, true, std::future::pending()),
        async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            stopped.store(true, Ordering::SeqCst);
        }
    );
    assert_eq!(result, Err(VoiceError::Cancelled));
    assert!(start.elapsed() < delay + Duration::from_secs(2));
}
