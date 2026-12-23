// Purpose: Execute calendar reads and event creation, modification or deletion through the configured client.
// Invariants: Validate controls before mutation and preserve confirmation previews for notifications and deletion.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/calendar/actions.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/calendar_duration.rs
// ├── crates/jcode-base/src/google_calendar.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/calendar/actions.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/calendar_http_tests.rs
// └── crates/jcode-app-core/src/tool/calendar_http_tests/pagination.rs
use super::*;

#[async_trait]
impl Tool for CalendarTool {
    fn name(&self) -> &str {
        "calendar"
    }

    fn description(&self) -> &str {
        "Use Google Calendar: list calendars, view, create, update, and delete events."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "intent": crate::tool::intent_schema_property(),
                "action": {
                    "type": "string",
                    "enum": ["calendars", "list", "get", "create", "quick_add", "update", "delete"],
                    "description": "list covers the next 7 days by default. quick_add parses text like 'Lunch tomorrow 1pm'."
                },
                "calendar_id": {
                    "type": "string",
                    "description": "From 'calendars'. Default primary."
                },
                "event_id": { "type": "string" },
                "summary": { "type": "string", "description": "Title." },
                "description": { "type": "string" },
                "location": { "type": "string" },
                "start": {
                    "type": "string",
                    "description": "RFC 3339, local YYYY-MM-DDTHH:MM (time_zone or calendar zone), or YYYY-MM-DD all-day."
                },
                "end": {
                    "type": "string",
                    "description": "Start formats. Create default: +30m, or next day if all-day. Start-only updates preserve duration."
                },
                "time_zone": {
                    "type": "string",
                    "description": "IANA zone for local start/end."
                },
                "attendees": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Guest emails. Replaces the guest list on update."
                },
                "reminder_minutes": {
                    "type": "array",
                    "items": { "type": "integer" },
                    "description": "Popup reminders, minutes before start. [] for none; omit for calendar defaults."
                },
                "send_updates": {
                    "type": "string",
                    "enum": ["none", "all", "externalOnly"],
                    "description": "Email guests. Default none; anything else needs confirmed."
                },
                "time_min": { "type": "string", "description": "List window start. Default now." },
                "time_max": { "type": "string", "description": "List window end. Default 7 days after time_min." },
                "query": { "type": "string", "description": "Free-text search for list." },
                "text": { "type": "string", "description": "Text for quick_add." },
                "max_results": { "type": "integer", "description": "List page size (1-250, default 25). All matching pages are returned." },
                "confirmed": {
                    "type": "boolean",
                    "description": "Confirm delete or emailing guests."
                }
            }
        })
    }

    async fn execute(&self, input: Value, _ctx: ToolContext) -> Result<ToolOutput> {
        let params: CalendarInput = serde_json::from_value(input)?;

        if !self.client.is_configured() {
            return Ok(ToolOutput::new(self.client.not_configured_message()));
        }

        let calendar_id = params
            .calendar_id
            .clone()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| "primary".to_string());
        let event_id = || {
            params
                .event_id
                .as_deref()
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("event_id is required for {}", params.action))
        };

        match params.action.as_str() {
            "calendars" => {
                let calendars = self.client.list_calendars().await?;
                if calendars.is_empty() {
                    return Ok(ToolOutput::new("No calendars found."));
                }
                let lines: Vec<String> = calendars
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{}. {}", i + 1, format_calendar(c)))
                    .collect();
                Ok(ToolOutput::new(format!(
                    "Calendars ({}):\n\n{}",
                    calendars.len(),
                    lines.join("\n\n")
                )))
            }

            "list" | "search" => {
                let max = params.max_results.unwrap_or(25).clamp(1, 250);
                let time_min = match params.time_min.as_deref() {
                    Some(t) => to_rfc3339_bound(t)?,
                    None => chrono::Local::now().to_rfc3339(),
                };
                let time_max = match params.time_max.as_deref() {
                    Some(t) => to_rfc3339_bound(t)?,
                    None => (chrono::DateTime::parse_from_rfc3339(&time_min)?
                        + chrono::Duration::days(7))
                    .to_rfc3339(),
                };
                let events = self
                    .client
                    .list_events(
                        &calendar_id,
                        Some(&time_min),
                        Some(&time_max),
                        params.query.as_deref(),
                        max,
                    )
                    .await?;
                if events.is_empty() {
                    return Ok(ToolOutput::new(format!(
                        "No events between {} and {}.",
                        time_min, time_max
                    )));
                }
                let lines: Vec<String> = events
                    .iter()
                    .enumerate()
                    .map(|(i, e)| format!("{}. {}", i + 1, format_event(e)))
                    .collect();
                Ok(ToolOutput::new(format!(
                    "Events on {} from {} to {} ({}):\n\n{}",
                    calendar_id,
                    time_min,
                    time_max,
                    events.len(),
                    lines.join("\n\n")
                )))
            }

            "get" => {
                let event = self.client.get_event(&calendar_id, event_id()?).await?;
                Ok(ToolOutput::new(format_event(&event)))
            }

            "create" => {
                let send_updates = validate_send_updates(params.send_updates.as_deref())?;
                let body = self.event_body(&params, &calendar_id, true).await?;
                if send_updates != "none" && params.confirmed != Some(true) {
                    return Ok(ToolOutput::new(format!(
                        "Confirmation required: creating this event will email invitations ({}).\n\
                         Event: {}\n\
                         To confirm, call calendar again with the same parameters and confirmed: true. \
                         Or use send_updates: none to add guests without emailing them.",
                        send_updates,
                        serde_json::to_string_pretty(&Value::Object(body))?
                    )));
                }
                let event = self
                    .client
                    .create_event(&calendar_id, Value::Object(body), send_updates)
                    .await?;
                Ok(ToolOutput::new(format!(
                    "Event created.\n{}",
                    format_event(&event)
                )))
            }

            "quick_add" => {
                let text = params
                    .text
                    .as_deref()
                    .or(params.summary.as_deref())
                    .filter(|t| !t.trim().is_empty())
                    .ok_or_else(|| anyhow::anyhow!("text is required for quick_add"))?;
                let event = self.client.quick_add(&calendar_id, text).await?;
                Ok(ToolOutput::new(format!(
                    "Event created from text. Check the parsed time below.\n{}",
                    format_event(&event)
                )))
            }

            "update" => {
                let id = event_id()?;
                let send_updates = validate_send_updates(params.send_updates.as_deref())?;
                let body = self.event_body(&params, &calendar_id, false).await?;
                if body.is_empty() {
                    anyhow::bail!(
                        "Nothing to update. Pass summary, description, location, start/end, attendees, or reminder_minutes."
                    );
                }
                if send_updates != "none" && params.confirmed != Some(true) {
                    return Ok(ToolOutput::new(format!(
                        "Confirmation required: this update will email guests ({}).\n\
                         Changes: {}\n\
                         To confirm, call calendar again with the same parameters and confirmed: true.",
                        send_updates,
                        serde_json::to_string_pretty(&Value::Object(body))?
                    )));
                }
                let event = self
                    .client
                    .patch_event(&calendar_id, id, Value::Object(body), send_updates)
                    .await?;
                Ok(ToolOutput::new(format!(
                    "Event updated.\n{}",
                    format_event(&event)
                )))
            }

            "delete" => {
                let id = event_id()?;
                let send_updates = validate_send_updates(params.send_updates.as_deref())?;
                if params.confirmed != Some(true) {
                    let preview = match self.client.get_event(&calendar_id, id).await {
                        Ok(event) => format_event(&event),
                        Err(e) => format!("(could not load event {}: {})", id, e),
                    };
                    return Ok(ToolOutput::new(format!(
                        "Confirmation required to delete this event:\n{}\n\n\
                         To confirm, call calendar again with action 'delete', the same event_id, and confirmed: true.",
                        preview
                    )));
                }
                self.client
                    .delete_event(&calendar_id, id, send_updates)
                    .await?;
                Ok(ToolOutput::new(format!("Event {} deleted.", id)))
            }

            other => Ok(ToolOutput::new(format!(
                "Unknown calendar action '{}'. Use calendars, list, get, create, quick_add, update, or delete.",
                other
            ))),
        }
    }
}
