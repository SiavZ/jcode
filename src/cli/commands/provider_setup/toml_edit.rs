// Purpose: Edit provider sections in config.toml as text.
// Invariants: Lines outside the edited sections are kept, comments included.
// Outbound module/file tree:
// src/cli/commands/provider_setup/toml_edit.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// └── external: serde_json [runtime]
use crate::config::{NamedProviderAuth, NamedProviderConfig};

pub(super) fn append_profile_section(
    mut content: String,
    name: &str,
    profile: &NamedProviderConfig,
) -> String {
    if !content.trim().is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    if !content.is_empty() && !content.ends_with("\n\n") {
        content.push('\n');
    }

    content.push_str(&format!("[providers.{name}]\n"));
    content.push_str("type = \"openai-compatible\"\n");
    content.push_str(&format!("base_url = {}\n", toml_quote(&profile.base_url)));
    content.push_str(&format!(
        "auth = {}\n",
        toml_quote(auth_label(&profile.auth))
    ));
    if let Some(header) = profile.auth_header.as_deref() {
        content.push_str(&format!("auth_header = {}\n", toml_quote(header)));
    }
    if let Some(api_key_env) = profile.api_key_env.as_deref() {
        content.push_str(&format!("api_key_env = {}\n", toml_quote(api_key_env)));
    }
    if let Some(env_file) = profile.env_file.as_deref() {
        content.push_str(&format!("env_file = {}\n", toml_quote(env_file)));
    }
    if let Some(default_model) = profile.default_model.as_deref() {
        content.push_str(&format!("default_model = {}\n", toml_quote(default_model)));
    }
    if let Some(requires_api_key) = profile.requires_api_key {
        content.push_str(&format!("requires_api_key = {requires_api_key}\n"));
    }
    if profile.provider_routing {
        content.push_str("provider_routing = true\nallow_provider_pinning = true\n");
    }
    if profile.model_catalog {
        content.push_str("model_catalog = true\n");
    }

    for model in &profile.models {
        content.push_str(&format!("\n[[providers.{name}.models]]\n"));
        content.push_str(&format!("id = {}\n", toml_quote(&model.id)));
        if let Some(limit) = model.context_window {
            content.push_str(&format!("context_window = {limit}\n"));
        }
    }

    content
}

pub(super) fn upsert_provider_defaults(content: String, profile: &str, model: &str) -> String {
    let mut lines = split_lines_lossy(&content);
    let provider_idx = lines
        .iter()
        .position(|line| toml_header_path(line).is_some_and(|path| path == ["provider"]));

    let Some(idx) = provider_idx else {
        let mut prefix = String::from("[provider]\n");
        prefix.push_str(&format!("default_provider = {}\n", toml_quote(profile)));
        prefix.push_str(&format!("default_model = {}\n\n", toml_quote(model)));
        if content.trim().is_empty() {
            return prefix;
        }
        return format!("{prefix}{}", content.trim_start_matches('\n'));
    };

    let end = lines
        .iter()
        .enumerate()
        .skip(idx + 1)
        .find(|(_, line)| toml_header_path(line).is_some())
        .map(|(line_idx, _)| line_idx)
        .unwrap_or(lines.len());

    upsert_key_in_range(
        &mut lines,
        idx + 1,
        end,
        "default_provider",
        &toml_quote(profile),
    );
    let end = lines
        .iter()
        .enumerate()
        .skip(idx + 1)
        .find(|(_, line)| toml_header_path(line).is_some())
        .map(|(line_idx, _)| line_idx)
        .unwrap_or(lines.len());
    upsert_key_in_range(
        &mut lines,
        idx + 1,
        end,
        "default_model",
        &toml_quote(model),
    );

    join_lines(lines)
}

fn upsert_key_in_range(lines: &mut Vec<String>, start: usize, end: usize, key: &str, value: &str) {
    for line in lines.iter_mut().take(end).skip(start) {
        if line_has_toml_key(line, key) {
            *line = format!("{key} = {value}");
            return;
        }
    }
    lines.insert(end, format!("{key} = {value}"));
}

pub(super) fn remove_named_provider_sections(content: &str, name: &str) -> String {
    let lines = split_lines_lossy(content);
    let mut kept = Vec::with_capacity(lines.len());
    let mut skip = false;

    for line in lines {
        if let Some(path) = toml_header_path(&line) {
            skip = matches!(path.as_slice(), [table, profile, ..] if table == "providers" && profile == name);
        }
        if !skip {
            kept.push(line);
        }
    }

    join_lines(kept)
}

/// Key path of a table header line, or None for any other line.
// shortcut: a lone `["a"]` line inside a multi-line array still reads as a header, use a TOML editor if that is ever hit.
fn toml_header_path(line: &str) -> Option<Vec<String>> {
    if !line.trim_start().starts_with('[') {
        return None;
    }
    let mut value = toml::Value::Table(toml::from_str(line).ok()?);
    let mut path = Vec::new();
    loop {
        value = match value {
            toml::Value::Array(mut tables) => tables.pop()?,
            toml::Value::Table(table) => match table.into_iter().next() {
                Some((key, nested)) => {
                    path.push(key);
                    nested
                }
                None => return Some(path),
            },
            _ => return None,
        };
    }
}

fn line_has_toml_key(line: &str, key: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

fn split_lines_lossy(content: &str) -> Vec<String> {
    content.lines().map(ToString::to_string).collect()
}

fn join_lines(lines: Vec<String>) -> String {
    let mut joined = lines.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

pub(super) fn auth_label(auth: &NamedProviderAuth) -> &'static str {
    match auth {
        NamedProviderAuth::Bearer => "bearer",
        NamedProviderAuth::Header => "header",
        NamedProviderAuth::None => "none",
    }
}

fn toml_quote(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|error| {
        crate::logging::warn(&format!(
            "failed to quote provider config string with serde_json: {error}"
        ));
        format!("\"{}\"", value.escape_default())
    })
}
