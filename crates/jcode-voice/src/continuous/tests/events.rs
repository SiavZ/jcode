// Purpose: Exercise caption scoring, inflight claims, context construction and telemetry coalescing.
// Invariants: Check dispatch payloads and keep accepted requests distinct from background speech.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/tests/events.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/history.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

pub(super) fn queue() -> Events {
    Events {
        history: history::History::default(),
        context: GateContext::default(),
        queue: VecDeque::new(),
        quiet: QuietWindow::default(),
        notify: Arc::new(tokio::sync::Notify::new()),
    }
}

pub(super) fn classify(events: &mut Events, id: u64, text: &str, raw: Option<f64>) {
    events.push(ContinuousEvent::Caption {
        id,
        text: text.into(),
    });
    let score = raw.map(|p| {
        gate_answer(
            &serde_json::json!({"answers":{"directed":{"noul":p}}}),
            0.97,
        )
        .unwrap()
    });
    let mut audio = events.history.begin();
    audio.append(&[id as i16, -9]);
    events.classified(ClassifiedCaption {
        audio,
        id,
        text: text.into(),
        score,
    });
}

pub(super) fn check_dispatch(events: &mut Events, id: u64) {
    if id == 3 {
        let Some(ContinuousEvent::Transcript {
            id: 3,
            text: payload,
        }) = events.queue.pop_front()
        else {
            panic!("missing accepted request")
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
            serde_json::json!({"trigger":"request","background_transcript":["ambient","unscored"]})
        );
    }
}

pub(super) fn check_inflight_claim(now: Instant) {
    // Speech still at the gate is claimed, and its later score dropped.
    let mut events = queue();
    events.context.remember_at(6, "before", now);
    events.context.inflight = Some((7, "just said".into()));
    assert!(events.manual_trigger());
    check_manual_payload(&mut events);
    events.classified(ClassifiedCaption {
        audio: Default::default(),
        id: 7,
        text: "just said".into(),
        score: Some((0.99, true)),
    });
    assert!(events.queue.is_empty(), "claimed caption is not sent twice");
    assert!(events.context.background.is_empty());
}

fn check_manual_payload(events: &mut Events) {
    let Some(ContinuousEvent::Transcript {
        id: 7,
        text: payload,
    }) = events.queue.pop_front()
    else {
        panic!("manual trigger queued nothing")
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
        serde_json::json!({"trigger":"just said","background_transcript":["before"]})
    );
}

pub(super) fn revise_caption(e: &mut Events) {
    let caption = |id, text: &str| ContinuousEvent::Caption {
        id,
        text: text.into(),
    };
    e.push(caption(1, "start"));
    e.push(ContinuousEvent::CaptionScore {
        id: 1,
        probability: 0.98,
        accepted: true,
    });
    e.push(caption(2, "another"));
    e.push(caption(1, "revised"));
}

pub(super) fn flood_telemetry(e: &mut Events) {
    for _ in 0..1000 {
        e.push(ContinuousEvent::Rejected("no".into()));
        e.push(ContinuousEvent::Level(0.1));
        e.push(ContinuousEvent::Caption {
            id: 1,
            text: "ambient".into(),
        });
    }
}

pub(super) fn check_coalesced(e: &Events) {
    assert_eq!(
        e.queue
            .iter()
            .filter(|e| matches!(e, ContinuousEvent::Caption { .. }))
            .count(),
        1
    );
    assert_eq!(
        e.queue
            .iter()
            .filter(|e| matches!(e, ContinuousEvent::Level(_)))
            .count(),
        1
    );
}

pub(super) fn fill_with_requests(e: &mut Events) {
    let request = |id| ContinuousEvent::Transcript {
        id,
        text: "private".into(),
    };
    let final_text = |id| ContinuousEvent::Continuation {
        id,
        text: "private".into(),
    };
    assert_eq!(request(7).discard_marker(), Some((7, "accepted_discarded")));
    assert_eq!(
        final_text(7).discard_marker(),
        Some((7, "continuation_discarded"))
    );
    for id in 1..=32 {
        e.push(request(id));
    }
    e.push(ContinuousEvent::Caption {
        id: 34,
        text: "ambient".into(),
    });
    assert_eq!(
        e.queue.front().unwrap().discard_marker(),
        Some((1, "accepted_discarded"))
    );
}

pub(super) fn check_threshold() {
    assert!(
        !gate_answer(
            &serde_json::json!({"answers":{"directed":{"noul":0.94}}}),
            0.95
        )
        .unwrap()
        .1
    );
    assert!(
        gate_answer(
            &serde_json::json!({"answers":{"directed":{"noul":0.95}}}),
            0.95
        )
        .unwrap()
        .1
    );
}

pub(super) fn check_candidate(ctx: &GateContext, trigger: &str) {
    let wire = ctx.state(trigger, false);
    let state: serde_json::Value = serde_json::from_str(wire.as_str().unwrap()).unwrap();
    assert_eq!(state["candidate"], trigger);
    assert_eq!(state["recent_chat"][0][1], "Which one?");
    assert_eq!(
        state["background_transcript"],
        serde_json::json!(["16", "17", "18", "19"])
    );
    let next = ctx.state("changed", false);
    let prefix = |s: &str| s.rsplit_once(",\"candidate\":").unwrap().0.to_owned();
    assert_eq!(
        prefix(wire.as_str().unwrap()),
        prefix(next.as_str().unwrap())
    );
}

pub(super) fn check_rejected_phrases() {
    for text in [
        "open settings",
        "thanks Jev",
        "Jev",
        "Jev is great",
        "I told Jev to open settings",
        "Jev, okay",
        "okay Jev",
    ] {
        assert!(directed_transcript(text, true).is_none(), "{text}");
    }
}

pub(super) fn check_recent_payload(id: u64, text: &str) {
    assert_eq!(id, 3);
    let payload: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({"trigger":"latest","background_transcript":["first"]})
    );
}
