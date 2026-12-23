// Purpose: Build sparse event bodies and preserve existing duration when an update supplies only a new start.
// Invariants: Use exclusive dates for all-day spans and elapsed instants for timed spans. Reject invalid or unknown durations.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/calendar_duration.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/calendar_zone.rs
// ├── crates/jcode-base/src/google_calendar.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/calendar_duration.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// └── crates/jcode-app-core/src/tool/calendar/actions.rs
//! Duration-preserving start-only updates. All-day durations are exclusive-end
//! date spans; timed durations are elapsed instants, including across DST.
use super::*;
use chrono::{DateTime, FixedOffset, NaiveDate};

impl CalendarTool {
    pub(super) async fn preserved_times(
        &self,
        params: &CalendarInput,
        calendar_id: &str,
        start: &ParsedTime,
    ) -> Result<(Value, Value)> {
        let id = params
            .event_id
            .as_deref()
            .context("event_id is required for update")?;
        let existing = self
            .client
            .get_event(calendar_id, id)
            .await
            .context("Could not read existing event duration; pass end explicitly")?;
        anyhow::ensure!(
            existing.get("endTimeUnspecified").and_then(Value::as_bool) != Some(true),
            "Existing event has no specified duration; pass end explicitly"
        );
        let old_start = existing
            .get("start")
            .context("Existing event has no start; pass end explicitly")?;
        let old_end = existing
            .get("end")
            .context("Existing event has no end; pass end explicitly")?;
        if let ParsedTime::Date(new_date) = start {
            let date = |value: &Value| -> Result<NaiveDate> {
                Ok(NaiveDate::parse_from_str(
                    value
                        .get("date")
                        .and_then(Value::as_str)
                        .context("Cannot change timed/all-day kind without an explicit end")?,
                    "%Y-%m-%d",
                )?)
            };
            let duration = date(old_end)? - date(old_start)?;
            anyhow::ensure!(
                duration > chrono::Duration::zero(),
                "Existing event has invalid duration; pass end explicitly"
            );
            let new_start = NaiveDate::parse_from_str(new_date, "%Y-%m-%d")?;
            let new_end = new_start
                .checked_add_signed(duration)
                .context("New event end is out of range")?;
            return Ok((
                json!({"date": new_date}),
                json!({"date": new_end.format("%Y-%m-%d").to_string()}),
            ));
        }
        let zone = params
            .time_zone
            .as_deref()
            .filter(|z| !z.trim().is_empty())
            .or_else(|| old_start.get("timeZone").and_then(Value::as_str))
            .map(|z| z.trim().to_string());
        let old_instant = |value: &Value| -> Result<DateTime<FixedOffset>> {
            let time = value
                .get("dateTime")
                .and_then(Value::as_str)
                .context("Cannot change timed/all-day kind without an explicit end")?;
            if let Ok(instant) = DateTime::parse_from_rfc3339(time) {
                return Ok(instant);
            }
            let zone = value
                .get("timeZone")
                .and_then(Value::as_str)
                .context("Existing event time has no offset or zone; pass end explicitly")?;
            zone::local_in_zone(time, zone)
        };
        let duration = old_instant(old_end)? - old_instant(old_start)?;
        anyhow::ensure!(
            duration > chrono::Duration::zero(),
            "Existing event has invalid duration; pass end explicitly"
        );
        let (instant, zone) = match start {
            ParsedTime::Absolute(dt) => (DateTime::parse_from_rfc3339(dt)?, zone),
            ParsedTime::Naive(dt) => {
                let zone = match zone {
                    Some(zone) => zone,
                    None => self.client.calendar_time_zone(calendar_id).await?,
                };
                (zone::local_in_zone(dt, &zone)?, Some(zone))
            }
            ParsedTime::Date(_) => anyhow::bail!("Expected a timed start"),
        };
        let end = instant
            .checked_add_signed(duration)
            .context("New event end is out of range")?;
        // UTC offsets make the two instants unambiguous. Retain the IANA zone
        // independently (important for recurring events); do not reuse a stale
        // winter/summer offset at the new end.
        let mut start_json = json!({"dateTime": instant.to_utc().to_rfc3339()});
        let mut end_json = json!({"dateTime": end.to_utc().to_rfc3339()});
        if let Some(zone) = zone {
            start_json["timeZone"] = json!(zone);
            end_json["timeZone"] = json!(zone);
        }
        Ok((start_json, end_json))
    }
}

#[path = "calendar_zone.rs"]
mod zone;

impl CalendarTool {
    /// Resolve the time zone for naive times: explicit param, else the
    /// calendar's own default zone.
    async fn resolve_time_zone(
        &self,
        params: &CalendarInput,
        calendar_id: &str,
        times: &[&ParsedTime],
    ) -> Result<Option<String>> {
        if let Some(tz) = params.time_zone.as_deref().filter(|t| !t.trim().is_empty()) {
            return Ok(Some(tz.trim().to_string()));
        }
        if times.iter().any(|t| matches!(t, ParsedTime::Naive(_))) {
            return self
                .client
                .calendar_time_zone(calendar_id)
                .await
                .map(Some)
                .context("Could not look up the calendar's time zone; pass time_zone explicitly");
        }
        Ok(None)
    }

    /// Fields shared by create and update. Only supplied fields are set.
    pub(super) async fn event_body(
        &self,
        params: &CalendarInput,
        calendar_id: &str,
        require_times: bool,
    ) -> Result<Map<String, Value>> {
        let mut body = Map::new();
        if let Some(v) = &params.summary {
            body.insert("summary".into(), json!(v));
        }
        if let Some(v) = &params.description {
            body.insert("description".into(), json!(v));
        }
        if let Some(v) = &params.location {
            body.insert("location".into(), json!(v));
        }
        if let Some(v) = &params.attendees {
            body.insert("attendees".into(), attendees_json(v));
        }
        if let Some(v) = &params.reminder_minutes {
            body.insert("reminders".into(), reminders_json(v));
        }

        let start = params
            .start
            .as_deref()
            .map(google_calendar::parse_time)
            .transpose()?;
        let end = params
            .end
            .as_deref()
            .map(google_calendar::parse_time)
            .transpose()?;
        if require_times && start.is_none() {
            anyhow::bail!("start is required for create");
        }
        if start.is_none() && end.is_some() {
            anyhow::bail!("Pass start together with end when changing an event's time");
        }
        if let Some(start) = start {
            if !require_times && end.is_none() {
                let (start, end) = self.preserved_times(params, calendar_id, &start).await?;
                body.insert("start".into(), start);
                body.insert("end".into(), end);
                return Ok(body);
            }
            let end = match end {
                Some(end) => end,
                None => default_end(&start)?,
            };
            if matches!(start, ParsedTime::Date(_)) != matches!(end, ParsedTime::Date(_)) {
                anyhow::bail!("start and end must both be dates (all-day) or both be times");
            }
            let tz = self
                .resolve_time_zone(params, calendar_id, &[&start, &end])
                .await?;
            body.insert(
                "start".into(),
                to_event_time(&start, tz.as_deref())?.to_json(),
            );
            body.insert("end".into(), to_event_time(&end, tz.as_deref())?.to_json());
        }
        Ok(body)
    }
}
