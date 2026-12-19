// Purpose: Check parsed time variants, outgoing event JSON and displayed event details.
// Invariants: Retain date-only inputs and local time zone semantics and reject invalid time strings.
// Outbound module/file tree:
// crates/jcode-base/src/google_calendar/tests.rs
// ├── crates/jcode-base/src/google_calendar.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn parse_time_classifies_inputs() {
    assert_eq!(
        parse_time("2026-10-05T19:00:00-07:00").unwrap(),
        ParsedTime::Absolute("2026-10-05T19:00:00-07:00".into())
    );
    assert_eq!(
        parse_time("2026-10-06T02:00:00Z").unwrap(),
        ParsedTime::Absolute("2026-10-06T02:00:00+00:00".into())
    );
    assert_eq!(
        parse_time("2026-10-05 19:00").unwrap(),
        ParsedTime::Naive("2026-10-05T19:00:00".into())
    );
    assert_eq!(
        parse_time("2026-10-05T07:30:15").unwrap(),
        ParsedTime::Naive("2026-10-05T07:30:15".into())
    );
    assert_eq!(
        parse_time("2026-10-05").unwrap(),
        ParsedTime::Date("2026-10-05".into())
    );
    assert!(parse_time("tomorrow at 7").is_err());
}

#[test]
fn event_time_json_shapes() {
    assert_eq!(
        EventTime::Local {
            date_time: "2026-10-05T19:00:00".into(),
            time_zone: "America/Los_Angeles".into()
        }
        .to_json(),
        json!({"dateTime": "2026-10-05T19:00:00", "timeZone": "America/Los_Angeles"})
    );
    assert_eq!(
        EventTime::Date("2026-10-05".into()).to_json(),
        json!({"date": "2026-10-05"})
    );
}

#[test]
fn format_event_includes_key_fields() {
    let event = json!({
        "id": "abc",
        "summary": "Respond to Getty",
        "start": {"dateTime": "2026-10-05T19:00:00-07:00"},
        "end": {"dateTime": "2026-10-05T19:30:00-07:00"},
        "attendees": [{"email": "a@example.com", "responseStatus": "accepted"}],
        "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": 0}]},
        "htmlLink": "https://calendar.google.com/x"
    });
    let out = format_event(&event);
    assert!(out.starts_with("Respond to Getty"));
    assert!(out.contains("2026-10-05T19:00:00-07:00 -> 2026-10-05T19:30:00-07:00"));
    assert!(out.contains("a@example.com (accepted)"));
    assert!(out.contains("popup 0m before"));
    assert!(out.contains("ID: abc"));

    let all_day =
        json!({"id": "d", "start": {"date": "2026-10-06"}, "end": {"date": "2026-10-07"}});
    let out = format_event(&all_day);
    assert!(out.starts_with("(no title)"));
    assert!(out.contains("2026-10-06 (all day)"));
}
