// Purpose: Verify removal of page chrome, comment stripping, retained article content and output caps.
// Invariants: Keep angle brackets inside attributes out of prose and test truncation with multibyte characters.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/webfetch/tests.rs
// └── crates/jcode-app-core/src/tool/webfetch.rs
use super::*;

#[test]
fn strips_non_prose_elements() {
    let html = "<nav><a href='/x'>Menu</a></nav><p>Body text</p>\
                <aside>Related</aside><form><select><option>Pick</option></select></form>";
    let md = html_to_markdown(html);
    assert!(md.contains("Body text"));
    assert!(!md.contains("Menu"), "nav should be dropped: {md}");
    assert!(!md.contains("Related"), "aside should be dropped: {md}");
    assert!(
        !md.contains("Pick"),
        "form controls should be dropped: {md}"
    );
}

#[test]
fn keeps_article_header_and_footer_content() {
    // <header> usually holds the title/byline and <footer> can hold
    // article attribution, so neither is treated as chrome.
    let html = "<article><header><h1>Real Title</h1><p>By Author</p></header>\
                <p>Body</p><footer>Published 2026</footer></article>";
    let md = html_to_markdown(html);
    for needle in ["Real Title", "By Author", "Body", "Published 2026"] {
        assert!(md.contains(needle), "{needle} missing from {md}");
    }
}

#[test]
fn drops_empty_links_and_overlong_targets() {
    assert_eq!(render_link("https://example.com", ""), "");
    assert_eq!(render_link("#section", "Jump"), "Jump");
    let long = format!("https://example.com/?code={}", "a".repeat(MAX_URL_CHARS));
    assert_eq!(render_link(&long, "Run"), "Run");
    assert_eq!(
        render_link("https://example.com", "Home"),
        "[Home](https://example.com)"
    );
}

#[test]
fn strips_html_comments() {
    let md = html_to_markdown("<p>Keep</p><!-- build:12345 drop me -->");
    assert!(md.contains("Keep"));
    assert!(!md.contains("drop me"), "comment retained: {md}");
}

#[test]
fn does_not_leak_attributes_containing_angle_brackets() {
    // Parsoid-style tags embed JSON in attributes; a naive `<[^>]+>` regex
    // stops at the first `>` inside the value and dumps the rest as text.
    let html = r#"<span data-mw='{"wt":"[[a]] > [[b]]"}'>Visible</span>"#;
    let text = html_to_text(html);
    assert_eq!(text, "Visible");
}

#[test]
fn caps_output_length() {
    let long = "line of text\n".repeat(MAX_OUTPUT_CHARS);
    let (out, truncated) = truncate_output(long);
    assert!(truncated);
    assert!(out.len() <= MAX_OUTPUT_CHARS);
}

#[test]
fn keeps_short_output_intact() {
    let (out, truncated) = truncate_output("hello".to_string());
    assert!(!truncated);
    assert_eq!(out, "hello");
}

#[test]
fn truncation_respects_char_boundaries() {
    // Multi-byte chars straddling the cut must not panic or corrupt output.
    let long = "é".repeat(MAX_OUTPUT_CHARS);
    let (out, truncated) = truncate_output(long);
    assert!(truncated);
    assert!(out.chars().all(|c| c == 'é'));
}
