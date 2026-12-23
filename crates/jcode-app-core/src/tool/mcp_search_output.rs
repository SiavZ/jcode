// Purpose: Fit discovery results and optional server instructions within a shared token budget.
// Invariants: Clip descriptions at character boundaries before dropping schemas and add guidance only within the remaining budget.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mcp_search_output.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/mcp_search_output.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mcp/discovery.rs
// └── crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
use super::*;

pub(super) fn append_server_instructions(
    output: &mut String,
    server: &str,
    text: &str,
    budget: usize,
) {
    let mut chars = text.chars().count();
    while chars > 0 {
        let guidance = format!(
            "\n\n## Instructions from MCP server `{server}`\n{}",
            clip_description(text, chars)
        );
        if jcode_core::util::estimate_tokens(&format!("{output}{guidance}")) <= budget {
            output.push_str(&guidance);
            return;
        }
        chars /= 2;
    }
}

/// Clip `text` to `max` chars on a char boundary, marking the cut.
pub(super) fn clip_description(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

/// Render search matches within `budget` tokens. Tries the loosest settings
/// first: every match in full, then shorter descriptions, then full detail for
/// only the leading matches with the rest listed by name. The first rendering
/// that fits wins, so small results are never trimmed.
pub(super) fn fit_search_results(
    matches: &[McpSearchResult],
    budget: usize,
) -> Result<(String, usize)> {
    use jcode_core::util::estimate_tokens;
    let render = |detailed: usize, description_chars: Option<usize>| -> Result<String> {
        let head: Vec<McpSearchResult> = matches[..detailed]
            .iter()
            .map(|m| McpSearchResult {
                name: m.name.clone(),
                server: m.server.clone(),
                tool: m.tool.clone(),
                description: description_chars.map_or_else(
                    || m.description.clone(),
                    |max| clip_description(&m.description, max),
                ),
                input_schema: m.input_schema.clone(),
            })
            .collect();
        let mut out = serde_json::to_string(&head)?;
        if detailed < matches.len() {
            let rest: Vec<&str> = matches[detailed..]
                .iter()
                .map(|m| m.name.as_str())
                .collect();
            out.push_str(&format!(
                "\n\n{} more matches (names only; search for one by name for its schema): {}",
                rest.len(),
                rest.join(", ")
            ));
        }
        Ok(out)
    };
    let fits = |out: &String| estimate_tokens(out) <= budget;

    let full = render(matches.len(), None)?;
    if fits(&full) {
        return Ok((full, matches.len()));
    }
    // Shorten descriptions progressively, keeping every schema.
    let longest = matches
        .iter()
        .map(|m| m.description.chars().count())
        .max()
        .unwrap_or(0);
    let mut chars = longest / 2;
    while chars >= MIN_SEARCH_DESCRIPTION_CHARS {
        let out = render(matches.len(), Some(chars))?;
        if fits(&out) {
            return Ok((out, matches.len()));
        }
        chars /= 2;
    }
    // Keep full detail for as many leading matches as fit.
    let (mut lo, mut hi) = (0usize, matches.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&render(mid, Some(MIN_SEARCH_DESCRIPTION_CHARS))?) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Ok((render(lo, Some(MIN_SEARCH_DESCRIPTION_CHARS))?, lo))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_guidance_preserves_schema_capacity_and_the_shared_budget() {
        let schemas = r#"[{"name":"mcp__test__tool","input_schema":{"type":"object"}}]"#;
        let text = "Operational guidance. ".repeat(10_000);
        let mut output = schemas.to_string();
        append_server_instructions(&mut output, "test", &text, 300);
        assert!(output.starts_with(schemas));
        assert!(output.contains("Instructions from MCP server `test`"));
        assert!(jcode_core::util::estimate_tokens(&output) <= 300);
        let mut tight = schemas.to_string();
        append_server_instructions(
            &mut tight,
            "test",
            &text,
            jcode_core::util::estimate_tokens(schemas),
        );
        assert_eq!(tight, schemas);
    }
}
