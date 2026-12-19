// Purpose: Feed the event parser arbitrary byte splits and check endpoint validation.
// Invariants: Reject cross-origin targets and excessive partial lines, event data or chunk output.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/parsing_tests.rs
// ├── crates/jcode-base/src/mcp/remote/sse.rs
// └── external: reqwest [test]
use super::*;

#[test]
fn endpoint_origin_validation_accepts_relative_paths_only_on_configured_origin() {
    let base = reqwest::Url::parse("https://example.com/sse").unwrap();
    for endpoint in [
        "/messages?session=1",
        "messages",
        "https://example.com:443/messages",
    ] {
        assert!(validate_endpoint(&base, endpoint).is_ok(), "{endpoint}");
    }
    for endpoint in [
        "https://evil.com/message",
        "//evil.com/message",
        "http://example.com/message",
        "https://example.com:444/message",
        "https://user:pass@example.com/message",
        "/message#fragment",
        "file:///message",
    ] {
        assert!(validate_endpoint(&base, endpoint).is_err(), "{endpoint}");
    }
}

#[test]
fn sse_parser_arbitrary_byte_splits_bom_line_endings_and_empty_fields() {
    let data = "\u{feff}: comment\r\nevent: message\rdata: héllo 🦀\r\ndata: second\n\rdata\n\n";
    let mut parser = SseParser::default();
    let mut events = Vec::new();
    for byte in data.as_bytes() {
        events.extend(parser.push(&[*byte]).unwrap());
    }
    assert_eq!(
        events,
        vec![
            SseEvent {
                event: Some("message".into()),
                data: "héllo 🦀\nsecond".into()
            },
            SseEvent {
                event: None,
                data: String::new()
            }
        ]
    );
    assert!(
        parser
            .push(b"event: discarded\n\n: comment\n\n")
            .unwrap()
            .is_empty()
    );
    assert_eq!(parser.push(b"data: x\n\n").unwrap()[0].event, None);
}

#[test]
fn sse_parser_bounds_partial_lines_accumulated_events_and_chunk_output() {
    let mut parser = SseParser::default();
    for _ in 0..8 {
        parser.push(&vec![b'x'; 1024 * 1024]).unwrap();
    }
    assert!(parser.push(b"x").is_err());
    let mut parser = SseParser::default();
    let line = format!("data: {}\n", "x".repeat(1024 * 1024));
    for _ in 0..7 {
        parser.push(line.as_bytes()).unwrap();
    }
    assert!(parser.push(line.as_bytes()).is_err());
    let mut parser = SseParser::default();
    assert!(parser.push(&b"data\n\n".repeat(4097)).is_err());
}
