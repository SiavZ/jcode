// Purpose: Extract candidate JSON, validate it against the supplied schema and deserialize the requested type.
// Invariants: Validation reports preserve issue paths and keyword details. Quoted delimiters do not terminate nested JSON.
// Outbound module/file tree:
// crates/jcode-sdk/src/structured/validation.rs
// ├── crates/jcode-sdk/src/structured.rs
// ├── external: jsonschema [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
use super::*;

pub(super) fn validate_structured_text<T: DeserializeOwned>(
    text: &str,
    validator: &Validator,
    schema: &Value,
) -> Result<T, Vec<StructuredValidationIssue>> {
    let value = parse_json_from_text(text).map_err(|issue| vec![issue])?;
    let errors: Vec<_> = validator
        .iter_errors(&value)
        .map(|error| normalize_validation_error(&error, schema))
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }

    serde_json::from_value(value).map_err(|error| {
        vec![StructuredValidationIssue {
            path: "/".to_string(),
            keyword: "deserialize".to_string(),
            message: format!("valid JSON did not match the requested Rust type: {error}"),
            params: None,
        }]
    })
}

fn normalize_validation_error(
    error: &jsonschema::ValidationError<'_>,
    schema: &Value,
) -> StructuredValidationIssue {
    let path = error.instance_path().to_string();
    let keyword = error.kind().keyword().to_string();
    let (message, params) = ajv_style_details(error, schema);
    StructuredValidationIssue {
        path: if path.is_empty() {
            "/".to_string()
        } else {
            path
        },
        keyword,
        message,
        params,
    }
}

fn ajv_style_details(
    error: &jsonschema::ValidationError<'_>,
    schema: &Value,
) -> (String, Option<Map<String, Value>>) {
    use jsonschema::error::ValidationErrorKind;

    let mut params = Map::new();
    let message = match error.kind() {
        ValidationErrorKind::Type { .. } => {
            let expected = schema
                .pointer(&error.schema_path().to_string())
                .cloned()
                .unwrap_or(Value::Null);
            params.insert("type".to_string(), expected.clone());
            let expected = expected
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| expected.to_string());
            format!("must be {expected}")
        }
        ValidationErrorKind::Required { property } => {
            params.insert("missingProperty".to_string(), property.clone());
            format!("must have required property {property}")
        }
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            params.insert(
                "additionalProperties".to_string(),
                Value::Array(unexpected.iter().cloned().map(Value::String).collect()),
            );
            "must NOT have additional properties".to_string()
        }
        ValidationErrorKind::Minimum { limit } => {
            params.insert("comparison".to_string(), Value::String(">=".to_string()));
            params.insert("limit".to_string(), limit.clone());
            format!("must be >= {limit}")
        }
        ValidationErrorKind::Maximum { limit } => {
            params.insert("comparison".to_string(), Value::String("<=".to_string()));
            params.insert("limit".to_string(), limit.clone());
            format!("must be <= {limit}")
        }
        _ => error.to_string(),
    };
    (message, Some(params))
}

pub(super) fn parse_json_from_text(text: &str) -> Result<Value, StructuredValidationIssue> {
    let candidates = json_candidates(text);
    let mut last_error = "input was empty".to_string();
    for candidate in candidates {
        match serde_json::from_str(&candidate) {
            Ok(value) => return Ok(value),
            Err(error) => last_error = error.to_string(),
        }
    }
    Err(StructuredValidationIssue {
        path: "/".to_string(),
        keyword: "parse".to_string(),
        message: format!("invalid JSON: {last_error}"),
        params: None,
    })
}

fn json_candidates(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut candidates = vec![trimmed.to_string()];
    if let Some(inner) = trimmed
        .strip_prefix("```")
        .and_then(|value| value.strip_suffix("```"))
    {
        let inner = inner.trim();
        let body = if inner
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("json"))
        {
            inner[4..].trim()
        } else {
            inner
        };
        if !body.is_empty() && !candidates.iter().any(|candidate| candidate == body) {
            candidates.push(body.to_string());
        }
    }
    if let Some(container) = first_json_container(trimmed)
        && !candidates.iter().any(|candidate| candidate == container)
    {
        candidates.push(container.to_string());
    }
    candidates
}

fn first_json_container(text: &str) -> Option<&str> {
    let (start, first) = text
        .char_indices()
        .find(|(_, character)| matches!(character, '{' | '['))?;
    let mut stack = vec![if first == '{' { '}' } else { ']' }];
    let mut in_string = false;
    let mut escaped = false;

    for (offset, character) in text[start + first.len_utf8()..].char_indices() {
        let index = start + first.len_utf8() + offset;
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                if stack.pop() != Some(character) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(&text[start..index + character.len_utf8()]);
                }
            }
            _ => {}
        }
    }
    None
}
