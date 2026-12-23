// Purpose: Compare full session fanout latency with the original recipient vector implementation.
// Invariants: Drive equivalent attachment sets and separate measured timing from structural allocation assertions.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/state_fanout_tests/benchmark.rs
// ├── crates/jcode-app-core/src/server/live_status.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/state_fanout_tests.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

// Exact pre-optimization session fanout, retained only as a timing baseline.
async fn original_session_fanout(members: &Members, session_id: &str, event: ServerEvent) -> usize {
    crate::server::live_status::observe(session_id, &event);
    let targets = {
        let mut members = members.write().await;
        let Some(member) = members.get_mut(session_id) else {
            return 0;
        };
        member.event_txs.retain(|_, tx| !tx.is_closed());
        crate::stream_batching::note_session_targets(session_id, member.event_txs.keys());
        if member.event_txs.is_empty() {
            vec![member.event_tx.clone()]
        } else {
            if let Some((_, tx)) = member.event_txs.iter().next() {
                member.event_tx = tx.clone();
            }
            member.event_txs.values().cloned().collect::<Vec<_>>()
        }
    };
    send_event_to_targets(&targets, event)
}

#[tokio::test]
#[ignore = "manual comparative timing probe, not a timing assertion"]
async fn original_vs_new_full_session_fanout_microprobe() {
    const EVENTS: usize = 10_000;
    const ROUNDS: usize = 8;
    for count in [1, 4] {
        let session_id = format!("fanout-microprobe-{count}");
        let (mut member, _primary_rx) = swarm_member(&session_id);
        let mut receivers = Vec::new();
        for index in 0..count {
            let (tx, rx) = mpsc::unbounded_channel();
            member
                .event_txs
                .insert(format!("microprobe-{count}-{index}"), tx);
            receivers.push(rx);
        }
        member.event_tx = member.event_txs.values().next().unwrap().clone();
        let members = members(member);
        // Warm both code paths and channel blocks before measuring.
        for original in [true, false] {
            for _ in 0..100 {
                if original {
                    assert_eq!(
                        original_session_fanout(&members, &session_id, event("delta")).await,
                        count
                    );
                } else {
                    assert_eq!(
                        fanout_session_event(&members, &session_id, event("delta")).await,
                        count
                    );
                }
                for rx in &mut receivers {
                    assert_text(rx, "delta");
                }
            }
        }
        let mut original_samples = Vec::new();
        let mut new_samples = Vec::new();
        for round in 0..ROUNDS {
            // Alternate which implementation gets the first measurement.
            for original in [round % 2 == 0, round % 2 != 0] {
                let started = Instant::now();
                for _ in 0..EVENTS {
                    let delivered = if original {
                        original_session_fanout(&members, &session_id, event("delta")).await
                    } else {
                        fanout_session_event(&members, &session_id, event("delta")).await
                    };
                    assert_eq!(delivered, count);
                    // Match bounded steady-state delivery, never queue a burst.
                    for rx in &mut receivers {
                        assert_text(rx, "delta");
                    }
                }
                let elapsed = started.elapsed();
                if original {
                    original_samples.push(elapsed);
                } else {
                    new_samples.push(elapsed);
                }
            }
        }
        original_samples.sort_unstable();
        new_samples.sort_unstable();
        let original_ns = original_samples[ROUNDS / 2].as_nanos() / EVENTS as u128;
        let new_ns = new_samples[ROUNDS / 2].as_nanos() / EVENTS as u128;
        eprintln!(
            "full session fanout microprobe attachments={count} events_per_sample={EVENTS} rounds={ROUNDS} upper_median_original_ns_per_event={original_ns} upper_median_new_ns_per_event={new_ns} original_samples={original_samples:?} new_samples={new_samples:?}"
        );
    }
}
