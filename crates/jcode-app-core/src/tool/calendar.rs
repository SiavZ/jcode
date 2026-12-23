// Purpose: Define calendar inputs, default event lengths, query bounds and notification controls.
// Invariants: Require a zone for local times, default to no guest email and keep timed and all-day defaults distinct.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/calendar/actions.rs
// ├── crates/jcode-app-core/src/tool/calendar_duration.rs
// ├── crates/jcode-app-core/src/tool/calendar_http_tests.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-base/src/google_calendar.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/calendar/actions.rs
// ├── crates/jcode-app-core/src/tool/calendar_duration.rs
// ├── crates/jcode-app-core/src/tool/calendar_http_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// └── crates/jcode-app-core/src/tool/registry_builtins.rs
use super::{Tool, ToolContext, ToolOutput};
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::google_calendar::{
    self, CalendarClient, EventTime, ParsedTime, format_calendar, format_event,
};

const DEFAULT_EVENT_MINUTES: i64 = 30;

#[path = "calendar_duration.rs"]
mod duration;

#[cfg(test)]
#[path = "calendar_http_tests.rs"]
mod http_tests;

pub struct CalendarTool {
    client: CalendarClient,
}

impl CalendarTool {
    pub fn new() -> Self {
        Self {
            client: CalendarClient::new(),
        }
    }
}

#[derive(Deserialize, Default)]
struct CalendarInput {
    action: String,
    #[serde(default)]
    calendar_id: Option<String>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    end: Option<String>,
    #[serde(default)]
    time_zone: Option<String>,
    #[serde(default)]
    attendees: Option<Vec<String>>,
    #[serde(default)]
    reminder_minutes: Option<Vec<i64>>,
    #[serde(default)]
    send_updates: Option<String>,
    #[serde(default)]
    time_min: Option<String>,
    #[serde(default)]
    time_max: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    max_results: Option<u32>,
    #[serde(default)]
    confirmed: Option<bool>,
}

/// A naive time plus a resolved time zone, or an absolute/all-day time.
fn to_event_time(parsed: &ParsedTime, time_zone: Option<&str>) -> Result<EventTime> {
    Ok(match parsed {
        ParsedTime::Absolute(dt) => EventTime::Absolute(dt.clone()),
        ParsedTime::Date(d) => EventTime::Date(d.clone()),
        ParsedTime::Naive(dt) => EventTime::Local {
            date_time: dt.clone(),
            time_zone: time_zone
                .ok_or_else(|| anyhow::anyhow!("time_zone is required for local times"))?
                .to_string(),
        },
    })
}

/// Default end: 30 minutes after a timed start, or the next day for all-day.
fn default_end(start: &ParsedTime) -> Result<ParsedTime> {
    Ok(match start {
        ParsedTime::Absolute(dt) => {
            let dt = chrono::DateTime::parse_from_rfc3339(dt)?;
            ParsedTime::Absolute(
                (dt + chrono::Duration::minutes(DEFAULT_EVENT_MINUTES)).to_rfc3339(),
            )
        }
        ParsedTime::Naive(dt) => {
            let dt = chrono::NaiveDateTime::parse_from_str(dt, "%Y-%m-%dT%H:%M:%S")?;
            ParsedTime::Naive(
                (dt + chrono::Duration::minutes(DEFAULT_EVENT_MINUTES))
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string(),
            )
        }
        ParsedTime::Date(d) => {
            let d = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")?;
            ParsedTime::Date(
                (d + chrono::Duration::days(1))
                    .format("%Y-%m-%d")
                    .to_string(),
            )
        }
    })
}

/// List-window bounds must be RFC 3339. Naive inputs are read in the
/// machine's local time zone; dates mean local midnight.
fn to_rfc3339_bound(input: &str) -> Result<String> {
    use chrono::TimeZone;
    let local = |naive: chrono::NaiveDateTime| -> Result<String> {
        chrono::Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|dt| dt.to_rfc3339())
            .ok_or_else(|| anyhow::anyhow!("'{}' is not a valid local time", input))
    };
    match google_calendar::parse_time(input)? {
        ParsedTime::Absolute(dt) => Ok(dt),
        ParsedTime::Naive(dt) => local(chrono::NaiveDateTime::parse_from_str(
            &dt,
            "%Y-%m-%dT%H:%M:%S",
        )?),
        ParsedTime::Date(d) => local(
            chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d")?
                .and_hms_opt(0, 0, 0)
                .expect("midnight is valid"),
        ),
    }
}

fn validate_send_updates(value: Option<&str>) -> Result<&'static str> {
    match value.unwrap_or("none") {
        "none" => Ok("none"),
        "all" => Ok("all"),
        "externalOnly" | "external_only" => Ok("externalOnly"),
        other => anyhow::bail!(
            "Invalid send_updates '{}'. Use none, all, or externalOnly.",
            other
        ),
    }
}

fn reminders_json(minutes: &[i64]) -> Value {
    json!({
        "useDefault": false,
        "overrides": minutes
            .iter()
            .map(|m| json!({ "method": "popup", "minutes": (*m).clamp(0, 40320) }))
            .collect::<Vec<_>>(),
    })
}

fn attendees_json(emails: &[String]) -> Value {
    Value::Array(
        emails
            .iter()
            .map(|e| e.trim())
            .filter(|e| !e.is_empty())
            .map(|e| json!({ "email": e }))
            .collect(),
    )
}

mod actions;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_end_adds_thirty_minutes_or_one_day() {
        assert_eq!(
            default_end(&ParsedTime::Naive("2026-10-05T23:45:00".into())).unwrap(),
            ParsedTime::Naive("2026-10-06T00:15:00".into())
        );
        assert_eq!(
            default_end(&ParsedTime::Absolute("2026-10-05T19:00:00-07:00".into())).unwrap(),
            ParsedTime::Absolute("2026-10-05T19:30:00-07:00".into())
        );
        assert_eq!(
            default_end(&ParsedTime::Date("2026-12-31".into())).unwrap(),
            ParsedTime::Date("2027-01-01".into())
        );
    }

    #[test]
    fn naive_times_need_a_zone() {
        let naive = ParsedTime::Naive("2026-10-05T19:00:00".into());
        assert!(to_event_time(&naive, None).is_err());
        assert_eq!(
            to_event_time(&naive, Some("America/Los_Angeles")).unwrap(),
            EventTime::Local {
                date_time: "2026-10-05T19:00:00".into(),
                time_zone: "America/Los_Angeles".into()
            }
        );
    }

    #[test]
    fn send_updates_defaults_to_none_and_rejects_unknown() {
        assert_eq!(validate_send_updates(None).unwrap(), "none");
        assert_eq!(
            validate_send_updates(Some("external_only")).unwrap(),
            "externalOnly"
        );
        assert!(validate_send_updates(Some("everyone")).is_err());
    }

    #[test]
    fn reminders_override_defaults() {
        assert_eq!(
            reminders_json(&[0, 10]),
            json!({"useDefault": false, "overrides": [
                {"method": "popup", "minutes": 0},
                {"method": "popup", "minutes": 10}
            ]})
        );
        assert_eq!(
            reminders_json(&[]),
            json!({"useDefault": false, "overrides": []})
        );
    }

    #[test]
    fn list_bounds_accept_absolute_and_local_inputs() {
        assert_eq!(
            to_rfc3339_bound("2026-10-05T19:00:00-07:00").unwrap(),
            "2026-10-05T19:00:00-07:00"
        );
        let local = to_rfc3339_bound("2026-10-05").unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(&local).is_ok());
        assert!(local.starts_with("2026-10-05T00:00:00"));
    }

    #[tokio::test]
    async fn create_body_rejects_mixed_all_day_and_timed() {
        let tool = CalendarTool::new();
        let params = CalendarInput {
            action: "create".into(),
            start: Some("2026-10-05".into()),
            end: Some("2026-10-05T19:00:00-07:00".into()),
            ..Default::default()
        };
        let err = tool
            .event_body(&params, "primary", true)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("both be dates"), "{err}");
    }

    #[tokio::test]
    async fn create_body_with_offset_needs_no_zone_lookup() {
        let tool = CalendarTool::new();
        let params = CalendarInput {
            action: "create".into(),
            summary: Some("Respond to Getty".into()),
            start: Some("2026-10-05T19:00:00-07:00".into()),
            reminder_minutes: Some(vec![0]),
            ..Default::default()
        };
        let body = tool.event_body(&params, "primary", true).await.unwrap();
        assert_eq!(body["summary"], json!("Respond to Getty"));
        assert_eq!(
            body["start"],
            json!({"dateTime": "2026-10-05T19:00:00-07:00"})
        );
        assert_eq!(
            body["end"],
            json!({"dateTime": "2026-10-05T19:30:00-07:00"})
        );
        assert_eq!(body["reminders"]["overrides"][0]["minutes"], json!(0));
    }

    /// Read-only check against the real Google Calendar API using the saved
    /// login. Run with:
    /// `cargo test -p jcode-app-core --lib tool::calendar::tests::live_read_only -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "hits the live Google Calendar API with the saved login"]
    async fn live_read_only() {
        let ctx = || ToolContext {
            session_id: "calendar-live".to_string(),
            message_id: "message".to_string(),
            tool_call_id: "call".to_string(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: super::super::ToolExecutionMode::Direct,
        };
        let tool = CalendarTool::new();
        assert!(tool.client.is_configured(), "Calendar not granted");

        let calendars = tool
            .execute(json!({"action": "calendars"}), ctx())
            .await
            .unwrap()
            .output;
        println!("{calendars}");
        assert!(calendars.contains("(primary)"), "{calendars}");

        let events = tool
            .execute(
                json!({"action": "list", "time_min": "2026-10-05", "time_max": "2026-10-06"}),
                ctx(),
            )
            .await
            .unwrap()
            .output;
        println!("{events}");
        assert!(events.starts_with("Events on primary") || events.starts_with("No events"));

        // Local naive time resolves through the calendar's own zone lookup.
        let preview = tool
            .execute(
                json!({"action": "create", "summary": "dry run", "start": "2026-10-05T19:00",
                       "attendees": ["nobody@example.com"], "send_updates": "all"}),
                ctx(),
            )
            .await
            .unwrap()
            .output;
        println!("{preview}");
        assert!(preview.starts_with("Confirmation required"), "{preview}");
        assert!(preview.contains("\"timeZone\""), "{preview}");
    }

    /// Creates, updates, and deletes a throwaway event (no guests, no
    /// emails), and checks Gmail still works with the multi-service login.
    /// Run with:
    /// `cargo test -p jcode-app-core --lib tool::calendar::tests::live_write_round_trip -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "writes a temporary event to the live Google Calendar"]
    async fn live_write_round_trip() {
        let ctx = || ToolContext {
            session_id: "calendar-live".to_string(),
            message_id: "message".to_string(),
            tool_call_id: "call".to_string(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: super::super::ToolExecutionMode::Direct,
        };
        let tool = CalendarTool::new();
        let created = tool
            .execute(
                json!({"action": "create", "summary": "jcode calendar test (auto-deleted)",
                       "start": "2030-01-01T09:00", "reminder_minutes": []}),
                ctx(),
            )
            .await
            .unwrap()
            .output;
        println!("{created}");
        assert!(created.starts_with("Event created."), "{created}");
        assert!(created.contains("2030-01-01T09:00:00-08:00 -> 2030-01-01T09:30:00-08:00"));
        let id = created
            .lines()
            .find_map(|l| l.trim().strip_prefix("ID: "))
            .unwrap()
            .to_string();

        let updated = tool
            .execute(
                json!({"action": "update", "event_id": id, "summary": "jcode calendar test (renamed)",
                       "start": "2030-01-01T10:00", "end": "2030-01-01T11:00"}),
                ctx(),
            )
            .await
            .unwrap()
            .output;
        println!("{updated}");
        assert!(
            updated.contains("jcode calendar test (renamed)"),
            "{updated}"
        );
        assert!(updated.contains("2030-01-01T10:00:00-08:00 -> 2030-01-01T11:00:00-08:00"));

        let gated = tool
            .execute(json!({"action": "delete", "event_id": id}), ctx())
            .await
            .unwrap()
            .output;
        assert!(gated.starts_with("Confirmation required"), "{gated}");

        let deleted = tool
            .execute(
                json!({"action": "delete", "event_id": id, "confirmed": true}),
                ctx(),
            )
            .await
            .unwrap()
            .output;
        assert!(deleted.contains("deleted"), "{deleted}");
        let gone = tool
            .execute(json!({"action": "get", "event_id": id}), ctx())
            .await
            .map(|o| o.output)
            .unwrap_or_else(|e| e.to_string());
        assert!(gone.contains("cancelled") || gone.contains("404"), "{gone}");

        // Gmail must still work with a token that now covers several services.
        let gmail = crate::gmail::GmailClient::new();
        assert!(gmail.is_configured());
        let list = gmail.list_messages(None, None, 1).await.unwrap();
        assert!(list.messages.is_some_and(|m| !m.is_empty()));
    }
}
