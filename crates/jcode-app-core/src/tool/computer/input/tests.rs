// Purpose: Check modifier ordering, preparation failures, concurrent chord isolation and key parsing.
// Invariants: Use simulated flag snapshots and event sinks so the tests never post real keyboard input.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/computer/input/tests.rs
// ├── crates/jcode-app-core/src/tool/computer/input.rs
// ├── external: anyhow [test]
// └── external: core-graphics [test]
use super::*;

fn plan(chord: &str, baseline: CGEventFlags) -> Vec<ChordKeyEvent> {
    let (flags, code) = parse_chord(chord).unwrap();
    chord_event_plan(flags, code, baseline)
}

fn event(code: u16, down: bool, modifier: bool, flags: CGEventFlags) -> ChordKeyEvent {
    ChordKeyEvent {
        code,
        down,
        modifier,
        flags,
    }
}

#[test]
fn chord_plan_ctrl_g_releases_only_its_control_modifier() {
    let ctrl = CGEventFlags::CGEventFlagControl;
    let none = CGEventFlags::CGEventFlagNull;
    assert_eq!(
        plan("ctrl+g", none),
        vec![
            event(0x3B, true, true, ctrl),
            event(0x05, true, false, ctrl),
            event(0x05, false, false, ctrl),
            event(0x3B, false, true, none),
        ]
    );
}

#[test]
fn chord_plan_cmd_shift_a_releases_in_reverse_order() {
    let cmd = CGEventFlags::CGEventFlagCommand;
    let both = cmd | CGEventFlags::CGEventFlagShift;
    let none = CGEventFlags::CGEventFlagNull;
    assert_eq!(
        plan("cmd+shift+a", none),
        vec![
            event(0x37, true, true, cmd),
            event(0x38, true, true, both),
            event(0x00, true, false, both),
            event(0x00, false, false, both),
            event(0x38, false, true, cmd),
            event(0x37, false, true, none),
        ]
    );
}

#[test]
fn chord_plan_bare_key_does_not_inject_modifier_events() {
    let baseline = CGEventFlags::CGEventFlagShift | CGEventFlags::CGEventFlagAlphaShift;
    for flags in [CGEventFlags::CGEventFlagNull, baseline] {
        assert_eq!(
            plan("g", flags),
            vec![
                event(0x05, true, false, flags),
                event(0x05, false, false, flags),
            ]
        );
    }
}

#[test]
fn chord_plan_preserves_unrelated_held_modifiers() {
    let baseline = CGEventFlags::CGEventFlagShift | CGEventFlags::CGEventFlagAlphaShift;
    let active = baseline | CGEventFlags::CGEventFlagControl;
    assert_eq!(
        plan("ctrl+g", baseline),
        vec![
            event(0x3B, true, true, active),
            event(0x05, true, false, active),
            event(0x05, false, false, active),
            event(0x3B, false, true, baseline),
        ]
    );
}

#[test]
fn chord_plan_does_not_release_an_already_held_requested_modifier() {
    let baseline = CGEventFlags::CGEventFlagControl | CGEventFlags::CGEventFlagShift;
    assert_eq!(
        plan("ctrl+g", baseline),
        vec![
            event(0x05, true, false, baseline),
            event(0x05, false, false, baseline),
        ]
    );
}

#[test]
fn chord_plan_fn_and_option_restore_unrelated_baseline_flags() {
    let baseline = CGEventFlags::CGEventFlagAlphaShift | CGEventFlags::CGEventFlagCommand;
    let alt = baseline | CGEventFlags::CGEventFlagAlternate;
    let active = alt | CGEventFlags::CGEventFlagSecondaryFn;
    assert_eq!(
        plan("fn+alt+left", baseline),
        vec![
            event(0x3A, true, true, alt),
            event(0x3F, true, true, active),
            event(0x7B, true, false, active),
            event(0x7B, false, false, active),
            event(0x3F, false, true, alt),
            event(0x3A, false, true, baseline),
        ]
    );
}

#[test]
fn chord_preparation_failure_at_any_event_posts_nothing() {
    let plan = plan("cmd+shift+a", CGEventFlags::CGEventFlagNull);
    for failure_index in 0..plan.len() {
        let mut next_index = 0;
        let mut posted = Vec::new();
        let result = prepare_and_post_chord(
            &plan,
            |event| {
                let index = next_index;
                next_index += 1;
                if index == failure_index {
                    bail!("simulated CGEvent creation failure");
                }
                Ok(*event)
            },
            |event| posted.push(event),
        );
        assert!(result.is_err());
        assert!(posted.is_empty(), "partial chord at event {failure_index}");
    }
}

#[test]
fn chord_preparation_success_posts_the_entire_plan_in_order() {
    let plan = plan("ctrl+g", CGEventFlags::CGEventFlagNull);
    let mut posted = Vec::new();
    prepare_and_post_chord(&plan, |event| Ok(*event), |event| posted.push(event)).unwrap();
    assert_eq!(posted, plan);
}

#[test]
fn chord_transactions_do_not_adopt_each_others_modifiers() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Barrier};

    let baseline = CGEventFlags::CGEventFlagAlphaShift;
    let fake_flags = Arc::new(AtomicU64::new(baseline.bits()));
    let start = Arc::new(Barrier::new(3));
    let workers: Vec<_> = ["ctrl+g", "cmd+shift+a"]
        .into_iter()
        .map(|chord| {
            let fake_flags = Arc::clone(&fake_flags);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                for _ in 0..32 {
                    run_key_transaction(|| {
                        let before = fake_flags.load(Ordering::SeqCst);
                        assert_eq!(before, baseline.bits());
                        let plan = plan(chord, CGEventFlags::from_bits_truncate(before));
                        prepare_and_post_chord(
                            &plan,
                            |event| Ok(*event),
                            |event| {
                                fake_flags.store(event.flags.bits(), Ordering::SeqCst);
                                std::thread::yield_now();
                            },
                        )?;
                        assert_eq!(fake_flags.load(Ordering::SeqCst), baseline.bits());
                        Ok(())
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    start.wait();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(fake_flags.load(Ordering::SeqCst), baseline.bits());
}

#[test]
fn chord_snapshot_cannot_restore_a_concurrently_released_modifier() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, mpsc};

    let control = CGEventFlags::CGEventFlagControl;
    let flags = Arc::new(AtomicU64::new(control.bits()));
    let (snapshot_tx, snapshot_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let chord_flags = Arc::clone(&flags);
    let chord = std::thread::spawn(move || {
        run_key_transaction(|| {
            let baseline = CGEventFlags::from_bits_truncate(chord_flags.load(Ordering::SeqCst));
            snapshot_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            for event in plan("cmd+k", baseline) {
                chord_flags.store(event.flags.bits(), Ordering::SeqCst);
            }
            Ok(())
        })
        .unwrap();
    });
    snapshot_rx.recv().unwrap();
    let hold_flags = Arc::clone(&flags);
    let release = std::thread::spawn(move || {
        release_tx.send(()).unwrap();
        // key_hold uses this same transaction around its FlagsChanged event.
        run_key_transaction(|| {
            hold_flags.store(CGEventFlags::CGEventFlagNull.bits(), Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    });
    chord.join().unwrap();
    release.join().unwrap();
    assert_eq!(
        flags.load(Ordering::SeqCst),
        CGEventFlags::CGEventFlagNull.bits()
    );
}

#[test]
fn parses_modifier_only_chord() {
    let (flags, code) = parse_chord_opt("shift").unwrap();
    assert!(flags.contains(CGEventFlags::CGEventFlagShift));
    assert!(code.is_none());
}

#[test]
fn parses_chord_with_key() {
    let (flags, code) = parse_chord_opt("cmd+a").unwrap();
    assert!(flags.contains(CGEventFlags::CGEventFlagCommand));
    assert_eq!(code, Some(0x00));
}

#[test]
fn rejects_empty_chord() {
    assert!(parse_chord_opt("").is_err());
}

#[test]
fn modifier_keycodes_known() {
    assert_eq!(modifier_keycode("cmd"), Some(0x37));
    assert_eq!(modifier_keycode("shift"), Some(0x38));
    assert_eq!(modifier_keycode("nope"), None);
}
