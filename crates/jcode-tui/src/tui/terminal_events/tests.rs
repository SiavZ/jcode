// Purpose: Simulate fragmented color replies, ordinary input, focus changes and query deadlines.
// Invariants: Replay unrecognized key chords, withhold recognized replies and reject invalid color components.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/terminal_events/tests.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/terminal_events/background.rs
// └── external: crossterm [test]
#[test]
fn background_queries_bypass_tmux_cache_only_with_passthrough() {
    assert_eq!(super::background_query(false), b"\x1b]11;?\x1b\\");
    assert_eq!(
        super::background_query(true),
        b"\x1bPtmux;\x1b\x1b]11;?\x1b\x1b\\\x1b\\"
    );
}
use super::*;
use crossterm::event::KeyEvent;

#[test]
fn idle_timer_sleeps_until_the_next_query_instead_of_polling() {
    let now = Instant::now();
    let mut state = RuntimeTheme::default();
    // Queries disabled and nothing held: only the slow enablement recheck.
    assert_eq!(state.next_wake(now), now + DISABLED_RECHECK_INTERVAL);

    state.queries_enabled = true;
    assert_eq!(state.next_wake(now), now, "first query is due at once");
    state.last_query = Some(now);
    // No user input yet: a parked client keeps the slow cadence even if it
    // believes it is focused.
    assert_eq!(state.next_wake(now), now + UNFOCUSED_QUERY_INTERVAL);
    state.note_input(&key('x', KeyModifiers::NONE), now);
    assert_eq!(state.next_wake(now), now + QUERY_INTERVAL);
    assert!(QUERY_INTERVAL > PREFIX_TIMEOUT * 4);
    // Input went quiet: back to the slow cadence. Typing again makes the
    // overdue query due at once.
    let later = now + INPUT_IDLE_AFTER;
    assert_eq!(state.next_wake(later), now + UNFOCUSED_QUERY_INTERVAL);
    state.note_input(&key('x', KeyModifiers::NONE), later);
    assert_eq!(state.next_wake(later), now + QUERY_INTERVAL);
    state.note_input(&Event::FocusLost, later + INPUT_IDLE_AFTER);
    assert_eq!(state.last_input, Some(later), "losing focus is not input");
    state.note_input(&key('x', KeyModifiers::NONE), now);

    state.note_focus(&Event::FocusLost);
    assert_eq!(state.next_wake(now), now + UNFOCUSED_QUERY_INTERVAL);
    state.note_focus(&Event::FocusGained);
    assert_eq!(state.next_wake(now), now + QUERY_INTERVAL);
}

#[test]
fn held_report_and_tmux_cache_read_pull_the_timer_in() {
    let now = Instant::now();
    let mut state = RuntimeTheme {
        queries_enabled: true,
        last_query: Some(now),
        last_input: Some(now),
        ..RuntimeTheme::default()
    };
    // An Alt+] chord is held as a possible report prefix and must be
    // replayed after PREFIX_TIMEOUT even if no further input arrives.
    state.reports.push(key(']', KeyModifiers::ALT), now);
    assert_eq!(state.next_wake(now), now + PREFIX_TIMEOUT);
    state.reports.expire(now + PREFIX_TIMEOUT);
    assert_eq!(state.reports.ready.len(), 1);
    assert_eq!(state.next_wake(now), now + QUERY_INTERVAL);

    state.cache_query_at = Some(now + Duration::from_millis(100));
    assert_eq!(state.next_wake(now), now + Duration::from_millis(100));
}

fn key(ch: char, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(ch), modifiers))
}

fn report(filter: &mut ColorReports, body: &str, bel: bool, now: Instant) {
    filter.push(key(']', KeyModifiers::ALT), now);
    for ch in body.chars() {
        filter.push(key(ch, KeyModifiers::NONE), now);
    }
    filter.push(
        if bel {
            key('g', KeyModifiers::CONTROL)
        } else {
            key('\\', KeyModifiers::ALT)
        },
        now,
    );
}

#[test]
fn osc_reports_switch_both_directions_without_becoming_input() {
    let mut filter = ColorReports::default();
    let now = Instant::now();
    report(&mut filter, "11;rgb:ffff/ffff/ffff", false, now);
    assert_eq!(filter.mode.take(), Some(ThemeMode::Light));
    assert!(filter.ready.is_empty());
    report(&mut filter, "11;rgb:00/00/00", true, now);
    assert_eq!(filter.mode.take(), Some(ThemeMode::Dark));
    assert!(filter.ready.is_empty());
}

#[test]
fn ordinary_alt_chords_and_pastes_survive() {
    let mut filter = ColorReports::default();
    let now = Instant::now();
    let events = [
        key(']', KeyModifiers::ALT),
        key('x', KeyModifiers::NONE),
        Event::Paste("11;rgb:ff/ff/ff".into()),
    ];
    for event in &events {
        filter.push(event.clone(), now);
    }
    assert_eq!(filter.ready.into_iter().collect::<Vec<_>>(), events);
    assert_eq!(filter.mode, None);
}

#[test]
fn missing_split_escape_recovers_without_losing_next_key() {
    let now = Instant::now();
    let mut filter = ColorReports {
        body: "11;rgb:".into(),
        started: Some(now),
        split_escape: true,
        ..ColorReports::default()
    };
    let input = key('x', KeyModifiers::NONE);
    filter.push(input.clone(), now);
    assert_eq!(filter.ready.into_iter().collect::<Vec<_>>(), vec![input]);
    assert_eq!(filter.mode, None);
}

#[test]
fn fragmented_report_is_held_until_terminator() {
    let mut filter = ColorReports::default();
    let now = Instant::now();
    filter.push(key(']', KeyModifiers::ALT), now);
    for (i, ch) in "11;rgb:ffff/ffff/ffff".chars().enumerate() {
        filter.push(
            key(ch, KeyModifiers::NONE),
            now + Duration::from_millis(i as u64 * 10),
        );
        assert!(filter.ready.is_empty());
        assert_eq!(filter.mode, None);
    }
    filter.push(
        key('\\', KeyModifiers::ALT),
        now + Duration::from_millis(230),
    );
    assert_eq!(filter.mode, Some(ThemeMode::Light));
}

#[test]
fn reassembles_split_escape_introducer_and_terminator() {
    let now = Instant::now();
    let mut filter = ColorReports {
        expecting_until: Some(now + REPORT_TIMEOUT),
        ..ColorReports::default()
    };
    let escape = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    filter.push(escape.clone(), now);
    filter.push(
        key(']', KeyModifiers::NONE),
        now + Duration::from_millis(20),
    );
    for ch in "11;rgb:ffff/ffff/ffff".chars() {
        filter.push(key(ch, KeyModifiers::NONE), now + Duration::from_millis(40));
    }
    filter.push(escape, now + Duration::from_millis(60));
    filter.push(
        key('\\', KeyModifiers::NONE),
        now + Duration::from_millis(80),
    );
    assert_eq!(filter.mode, Some(ThemeMode::Light));
    assert!(filter.ready.is_empty());
    assert!(filter.expecting_until.is_none());
}

#[test]
fn genuine_escape_is_replayed_and_is_not_delayed_outside_a_query() {
    let now = Instant::now();
    let escape = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let mut filter = ColorReports::default();
    filter.push(escape.clone(), now);
    assert_eq!(filter.ready.pop_front(), Some(escape.clone()));
    filter.expecting_until = Some(now + REPORT_TIMEOUT);
    filter.push(escape.clone(), now);
    filter.expire(now + PREFIX_TIMEOUT);
    assert_eq!(filter.ready.pop_front(), Some(escape.clone()));
    filter.push(escape.clone(), now);
    filter.push(
        key('x', KeyModifiers::NONE),
        now + Duration::from_millis(20),
    );
    assert_eq!(filter.ready.pop_front(), Some(escape));
    assert_eq!(filter.ready.pop_front(), Some(key('x', KeyModifiers::NONE)));
}

#[test]
fn timeout_replays_unrecognized_chord_but_drops_partial_report() {
    let now = Instant::now();
    let mut filter = ColorReports::default();
    filter.push(key(']', KeyModifiers::ALT), now);
    filter.expire(now + PREFIX_TIMEOUT);
    assert_eq!(filter.ready.pop_front(), Some(key(']', KeyModifiers::ALT)));
    filter.push(key(']', KeyModifiers::ALT), now);
    for ch in "11;rgb:ff/".chars() {
        filter.push(key(ch, KeyModifiers::NONE), now);
    }
    filter.expire(now + REPORT_TIMEOUT);
    assert!(filter.ready.is_empty());
    filter.push(key('x', KeyModifiers::NONE), now + REPORT_TIMEOUT);
    assert_eq!(filter.ready.pop_front(), Some(key('x', KeyModifiers::NONE)));
}

#[test]
fn validates_color_components_and_ignores_alpha() {
    assert_eq!(
        parse_background_report("11;rgba:ffff/ffff/ffff/0000"),
        Some(ThemeMode::Light)
    );
    assert_eq!(
        parse_background_report("11;rgb:f/f/f"),
        Some(ThemeMode::Light)
    );
    for body in [
        "10;rgb:ff/ff/ff",
        "11;rgb:/ff/ff",
        "11;rgb:fffff/ff/ff",
        "11;rgb:gg/ff/ff",
        "11;rgb:ff/ff",
        "11;rgb:ff/ff/ff/ff",
    ] {
        assert_eq!(parse_background_report(body), None, "{body}");
    }
}
