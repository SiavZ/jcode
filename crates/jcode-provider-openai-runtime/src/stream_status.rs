//! Purpose: Attribute provider lifecycle logs to the request model without exposing credentials.
use super::*;
pub(super) fn log_openai_stream_lifecycle(
    level: jcode_base::logging::LogLevel,
    phase: &str,
    fields: Vec<(&str, String)>,
) {
    let mut owned = vec![
        ("phase".to_string(), phase.to_string()),
        ("provider".to_string(), "openai".to_string()),
    ];
    owned.extend(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_string(), value)),
    );
    jcode_base::logging::event(level, "PROVIDER_STREAM_LIFECYCLE", owned);
}

pub(super) fn openai_request_model(request: &Value) -> String {
    request
        .get("model")
        .and_then(|model| model.as_str())
        .unwrap_or("unknown")
        .to_string()
}
