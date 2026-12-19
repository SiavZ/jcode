// Purpose: Turn jcode and external session metadata and messages into scored search results with surrounding context lines.
// Invariants: Results respect source, role, working directory and date filters, hide system-like messages unless requested, down-weight tool-only messages and truncate context to 320 characters.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-import-core/src/lib.rs
// └── crates/jcode-session-types/src/lib.rs
use super::*;

pub(super) fn append_external_session_results(
    results: &mut Vec<SearchResult>,
    session: &ExternalSessionRecord,
    query: &QueryProfile,
    options: &SearchOptions,
) {
    if !external_session_matches_filters(session, options) {
        return;
    }
    if let Some(filter) = options.working_dir_filter.as_deref()
        && !session
            .working_dir
            .as_deref()
            .is_some_and(|working_dir| working_dir_matches(working_dir, filter))
    {
        return;
    }

    if role_filter_allows_metadata(options)
        && session_datetime_matches(session.updated_at, options.after, options.before)
        && let Some(match_score) = score_message_match(&external_metadata_text(session), query)
    {
        results.push(SearchResult {
            source: session.source.to_string(),
            session_id: format!("{}:{}", session.source, session.session_id),
            short_name: session.short_name.clone(),
            title: session.title.clone(),
            working_dir: session.working_dir.clone(),
            provider_key: session.provider_key.clone(),
            model: session.model.clone(),
            updated_at: session.updated_at,
            kind: SearchResultKind::Metadata,
            role: "metadata".to_string(),
            message_index: None,
            message_id: None,
            message_timestamp: None,
            snippet: match_score.snippet,
            score: match_score.score + 1.5,
            matched_terms: match_score.matched_terms,
            exact_match: match_score.exact_match,
            context: Vec::new(),
        });
    }

    for (message_index, msg) in session.messages.iter().enumerate() {
        if !role_filter_allows_external_message(&msg.role, options) {
            continue;
        }
        if !session_datetime_matches(
            msg.timestamp.unwrap_or(session.updated_at),
            options.after,
            options.before,
        ) {
            continue;
        }
        let Some(match_score) = score_message_match(&msg.text, query) else {
            continue;
        };
        results.push(SearchResult {
            source: session.source.to_string(),
            session_id: format!("{}:{}", session.source, session.session_id),
            short_name: session.short_name.clone(),
            title: session.title.clone(),
            working_dir: session.working_dir.clone(),
            provider_key: session.provider_key.clone(),
            model: session.model.clone(),
            updated_at: session.updated_at,
            kind: SearchResultKind::Message,
            role: msg.role.clone(),
            message_index: Some(message_index),
            message_id: msg.id.clone(),
            message_timestamp: msg.timestamp,
            snippet: match_score.snippet,
            score: match_score.score,
            matched_terms: match_score.matched_terms,
            exact_match: match_score.exact_match,
            context: build_external_context(&session.messages, message_index, options),
        });
    }
}

fn external_metadata_text(session: &ExternalSessionRecord) -> String {
    let mut fields = vec![
        format!("Source: {}", session.source),
        format!("Session ID: {}:{}", session.source, session.session_id),
        format!("Created: {}", format_datetime(session.created_at)),
        format!("Updated: {}", format_datetime(session.updated_at)),
        format!("Path: {}", session.path.display()),
    ];
    if let Some(title) = &session.title {
        fields.push(format!("Title: {title}"));
    }
    if let Some(working_dir) = &session.working_dir {
        fields.push(format!("Working directory: {working_dir}"));
    }
    if let Some(provider_key) = &session.provider_key {
        fields.push(format!("Provider: {provider_key}"));
    }
    if let Some(model) = &session.model {
        fields.push(format!("Model: {model}"));
    }
    fields.join("\n")
}

fn build_external_context(
    messages: &[ExternalMessageRecord],
    hit_index: usize,
    options: &SearchOptions,
) -> Vec<ResultContextLine> {
    if options.context_before == 0 && options.context_after == 0 {
        return Vec::new();
    }
    let start = hit_index.saturating_sub(options.context_before);
    let end = (hit_index + options.context_after + 1).min(messages.len());
    (start..end)
        .filter(|&idx| idx != hit_index)
        .filter_map(|idx| {
            let msg = &messages[idx];
            (!msg.text.trim().is_empty()).then(|| ResultContextLine {
                message_index: idx,
                role: msg.role.clone(),
                timestamp: msg.timestamp,
                text: truncate_context_text(&msg.text),
            })
        })
        .collect()
}

pub(super) fn append_session_results(
    results: &mut Vec<SearchResult>,
    session: &Session,
    query: &QueryProfile,
    options: &SearchOptions,
) {
    if !options.include_current && session.id == options.current_session_id {
        return;
    }
    if !jcode_session_matches_filters(session, options) {
        return;
    }

    if let Some(filter) = options.working_dir_filter.as_deref()
        && !session
            .working_dir
            .as_deref()
            .is_some_and(|working_dir| working_dir_matches(working_dir, filter))
    {
        return;
    }

    let todo_title = crate::todo::load_session_title(&session.id);
    let display_title = jcode_session_display_title(session, todo_title.as_deref());

    if role_filter_allows_metadata(options)
        && session_datetime_matches(session.updated_at, options.after, options.before)
        && let Some(match_score) =
            score_message_match(&metadata_text(session, display_title.as_deref()), query)
    {
        results.push(SearchResult {
            source: "jcode".to_string(),
            session_id: session.id.clone(),
            short_name: session.short_name.clone(),
            title: display_title.clone(),
            working_dir: session.working_dir.clone(),
            provider_key: session.provider_key.clone(),
            model: session.model.clone(),
            updated_at: session.updated_at,
            kind: SearchResultKind::Metadata,
            role: "metadata".to_string(),
            message_index: None,
            message_id: None,
            message_timestamp: None,
            snippet: match_score.snippet,
            score: match_score.score + 2.0,
            matched_terms: match_score.matched_terms,
            exact_match: match_score.exact_match,
            context: Vec::new(),
        });
    }

    for (message_index, msg) in session.messages.iter().enumerate() {
        if !options.include_system && is_system_like_message(msg) {
            continue;
        }
        if !role_filter_allows_message(msg, options) {
            continue;
        }
        if !session_datetime_matches(
            msg.timestamp.unwrap_or(session.updated_at),
            options.after,
            options.before,
        ) {
            continue;
        }

        let text = searchable_message_text(msg, options.include_tools);
        if text.is_empty() {
            continue;
        }

        let Some(match_score) = score_message_match(&text, query) else {
            continue;
        };

        let mut score = match_score.score;
        if is_tool_only_message(msg) {
            score *= 0.4;
        }

        results.push(SearchResult {
            source: "jcode".to_string(),
            session_id: session.id.clone(),
            short_name: session.short_name.clone(),
            title: display_title.clone(),
            working_dir: session.working_dir.clone(),
            provider_key: session.provider_key.clone(),
            model: session.model.clone(),
            updated_at: session.updated_at,
            kind: SearchResultKind::Message,
            role: role_label(msg).to_string(),
            message_index: Some(message_index),
            message_id: Some(msg.id.clone()),
            message_timestamp: msg.timestamp,
            snippet: match_score.snippet,
            score,
            matched_terms: match_score.matched_terms,
            exact_match: match_score.exact_match,
            context: build_jcode_context(&session.messages, message_index, options),
        });
    }
}

fn jcode_session_display_title(session: &Session, todo_title: Option<&str>) -> Option<String> {
    fn non_empty(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }

    non_empty(session.custom_title.as_deref())
        .or_else(|| {
            session
                .saved
                .then(|| non_empty(session.save_label.as_deref()))
                .flatten()
        })
        .or_else(|| non_empty(todo_title))
        .or_else(|| non_empty(session.title.as_deref()))
        .map(ToOwned::to_owned)
}

fn metadata_text(session: &Session, display_title: Option<&str>) -> String {
    let mut fields = vec![
        format!("Session ID: {}", session.id),
        format!("Updated: {}", format_datetime(session.updated_at)),
        format!("Created: {}", format_datetime(session.created_at)),
    ];

    if let Some(short_name) = &session.short_name {
        fields.push(format!("Short name: {short_name}"));
    }
    if let Some(title) = display_title {
        fields.push(format!("Title: {title}"));
    }
    if let Some(generated_title) = &session.title
        && Some(generated_title.as_str()) != display_title
    {
        fields.push(format!("Generated title: {generated_title}"));
    }
    if let Some(working_dir) = &session.working_dir {
        fields.push(format!("Working directory: {working_dir}"));
    }
    if let Some(save_label) = &session.save_label {
        fields.push(format!("Save label: {save_label}"));
    }
    if let Some(provider_key) = &session.provider_key {
        fields.push(format!("Provider: {provider_key}"));
    }
    if let Some(model) = &session.model {
        fields.push(format!("Model: {model}"));
    }

    fields.join("\n")
}

fn build_jcode_context(
    messages: &[StoredMessage],
    hit_index: usize,
    options: &SearchOptions,
) -> Vec<ResultContextLine> {
    if options.context_before == 0 && options.context_after == 0 {
        return Vec::new();
    }
    let start = hit_index.saturating_sub(options.context_before);
    let end = (hit_index + options.context_after + 1).min(messages.len());
    (start..end)
        .filter(|&idx| idx != hit_index)
        .filter_map(|idx| {
            let msg = &messages[idx];
            if !options.include_system && is_system_like_message(msg) {
                return None;
            }
            let text = searchable_message_text(msg, options.include_tools);
            if text.trim().is_empty() {
                return None;
            }
            Some(ResultContextLine {
                message_index: idx,
                role: role_label(msg).to_string(),
                timestamp: msg.timestamp,
                text: truncate_context_text(&text),
            })
        })
        .collect()
}

fn truncate_context_text(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= 320 {
        trimmed.to_string()
    } else {
        format!("{}...", trimmed.chars().take(320).collect::<String>())
    }
}

fn is_system_like_message(msg: &StoredMessage) -> bool {
    msg.has_context_display_role()
        || msg
            .content
            .iter()
            .find_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(text.trim_start()),
                _ => None,
            })
            .is_some_and(|text| text.starts_with("<system-reminder>"))
}

fn is_tool_only_message(msg: &StoredMessage) -> bool {
    let mut has_text = false;
    let mut has_tool = false;

    for block in &msg.content {
        match block {
            ContentBlock::Text { text, .. } if !text.trim().is_empty() => has_text = true,
            ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. } => has_tool = true,
            _ => {}
        }
    }

    has_tool && !has_text
}

fn role_label(msg: &StoredMessage) -> &'static str {
    match msg.display_role {
        Some(crate::session::StoredDisplayRole::JarvisUser) => "user",
        Some(crate::session::StoredDisplayRole::System) => "system",
        Some(crate::session::StoredDisplayRole::BackgroundTask) => "background",
        Some(crate::session::StoredDisplayRole::FileActivity) => "file_activity",
        None => match msg.role {
            crate::message::Role::User => "user",
            crate::message::Role::Assistant => "assistant",
        },
    }
}
