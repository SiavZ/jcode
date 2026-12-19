// Purpose: Normalize volatile fields and strings recursively for semantic frame comparisons.
// Invariants: Replace timestamp fields but preserve frame IDs and log regex compilation failures without panicking.
// Outbound module/file tree:
// crates/jcode-tui-visual-debug/src/normalize.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── external: regex [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-visual-debug/src/normalize.rs
// └── crates/jcode-tui-visual-debug/src/lib.rs
use crate::capture::FrameCapture;

/// Normalize a frame capture for stable comparisons.
/// Replaces timestamps, UUIDs, session IDs, and other volatile values with placeholders.
pub fn normalize_frame(frame: &FrameCapture) -> serde_json::Value {
    let json = serde_json::to_value(frame).unwrap_or(serde_json::Value::Null);
    normalize_json_value(json)
}

/// Recursively normalize JSON values, replacing volatile content.
fn normalize_json_value(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;

    match value {
        Value::String(s) => Value::String(normalize_string(&s)),
        Value::Array(arr) => Value::Array(arr.into_iter().map(normalize_json_value).collect()),
        Value::Object(map) => {
            let mut new_map = serde_json::Map::new();
            for (k, v) in map {
                // Skip timestamp fields entirely or normalize them
                if k == "timestamp" || k == "created_at" || k == "updated_at" {
                    new_map.insert(k, Value::String("<TIMESTAMP>".to_string()));
                } else if k == "frame_id" {
                    // Keep frame_id but note it's sequential
                    new_map.insert(k, v);
                } else {
                    new_map.insert(k, normalize_json_value(v));
                }
            }
            Value::Object(new_map)
        }
        other => other,
    }
}

/// Normalize a string by replacing volatile patterns with placeholders.
fn normalize_string(s: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;

    fn compile_regex(pattern: &str) -> Option<Regex> {
        match Regex::new(pattern) {
            Ok(regex) => Some(regex),
            Err(err) => {
                jcode_logging::warn(&format!(
                    "visual_debug: failed to compile normalization regex: {}",
                    err
                ));
                None
            }
        }
    }

    // Cached regex patterns for performance
    static UUID_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SESSION_ID_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static TIMESTAMP_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static ISO_DATE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static DURATION_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static PATH_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static ELAPSED_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static TOKENS_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let Some(uuid_re) = UUID_RE
        .get_or_init(|| {
            compile_regex(
                r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}",
            )
        })
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(session_id_re) = SESSION_ID_RE
        .get_or_init(|| compile_regex(r"session_[0-9a-zA-Z_]+"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(timestamp_re) = TIMESTAMP_RE
        .get_or_init(|| compile_regex(r"\d{10,13}"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(iso_date_re) = ISO_DATE_RE
        .get_or_init(|| compile_regex(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(duration_re) = DURATION_RE
        .get_or_init(|| compile_regex(r"\d+(\.\d+)?s"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(path_re) = PATH_RE
        .get_or_init(|| compile_regex(r"/(?:home|Users)/[^/\s]+"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(elapsed_re) = ELAPSED_RE
        .get_or_init(|| compile_regex(r"\d+m?\d*s"))
        .as_ref()
    else {
        return s.to_string();
    };
    let Some(tokens_re) = TOKENS_RE
        .get_or_init(|| compile_regex(r"\d+[kK]? tokens?"))
        .as_ref()
    else {
        return s.to_string();
    };

    let mut result = s.to_string();

    // Replace in order of specificity (most specific first)
    result = uuid_re.replace_all(&result, "<UUID>").to_string();
    result = session_id_re
        .replace_all(&result, "<SESSION_ID>")
        .to_string();
    result = iso_date_re.replace_all(&result, "<ISO_DATE>").to_string();
    result = elapsed_re.replace_all(&result, "<ELAPSED>").to_string();
    result = tokens_re.replace_all(&result, "<TOKENS>").to_string();
    result = duration_re.replace_all(&result, "<DURATION>").to_string();
    result = path_re.replace_all(&result, "<HOME>").to_string();

    // Only replace long timestamps that aren't part of other patterns
    if result.len() < 20 {
        result = timestamp_re.replace_all(&result, "<TIMESTAMP>").to_string();
    }

    result
}

/// Compare two frames for semantic equality (ignoring volatile fields).
pub fn frames_equal_normalized(a: &FrameCapture, b: &FrameCapture) -> bool {
    let norm_a = normalize_frame(a);
    let norm_b = normalize_frame(b);
    norm_a == norm_b
}
