// Purpose: Check calendar and event listing across empty, short and failing response pages.
// Invariants: Preserve query filters across page tokens and reject partial success after a later page fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/calendar_http_tests/pagination.rs
// ├── crates/jcode-app-core/src/tool/calendar/actions.rs
// ├── crates/jcode-app-core/src/tool/calendar_http_tests.rs
// ├── crates/jcode-base/src/google_calendar.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

fn query(request: &str) -> std::collections::BTreeMap<String, String> {
    let target = request.split_whitespace().nth(1).unwrap();
    reqwest::Url::parse(&format!("http://127.0.0.1{target}"))
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[tokio::test]
async fn calendars_counts_every_page() {
    let fake = Fake::new(vec![
        (
            200,
            json!({"items":[{"summary":"First"}],"nextPageToken":"a +/&"}),
        ),
        (200, json!({"items":[{"summary":"Second"}]})),
    ])
    .await;
    let output = fake
        .tool()
        .execute(json!({"action":"calendars"}), ctx())
        .await
        .unwrap()
        .output;
    assert!(output.contains("Calendars (2)") && output.contains("Second"));
    let requests = fake.finish().await;
    assert!(requests[1].0.starts_with("GET /users/me/calendarList?"));
    let mut params = query(&requests[1].0);
    assert_eq!(params.remove("pageToken").as_deref(), Some("a +/&"));
    assert_eq!(params, query(&requests[0].0));
}

#[tokio::test]
async fn list_traverses_empty_and_short_pages_with_identical_filters() {
    let fake = Fake::new(vec![
        (
            200,
            json!({"items":[{"id":"one","summary":"First"}],"nextPageToken":"a +/&"}),
        ),
        (200, json!({"items":[],"nextPageToken":"b"})),
        (
            200,
            json!({"items":[{"id":"two","summary":"Later meeting"}]}),
        ),
    ])
    .await;
    let output = fake
        .tool()
        .execute(
            json!({"action":"list", "calendar_id":"team@example.test",
        "time_min":"2026-10-21T00:00:00Z", "time_max":"2026-10-28T00:00:00Z",
        "query":"a + b", "max_results":1}),
            ctx(),
        )
        .await
        .unwrap()
        .output;
    assert!(output.contains("First") && output.contains("Later meeting"));
    assert!(output.contains("(2)"));
    let requests = fake.finish().await;
    assert_eq!(requests.len(), 3);
    let first = query(&requests[0].0);
    assert_eq!(first["maxResults"], "1");
    assert_eq!(first["q"], "a + b");
    assert_eq!(first["singleEvents"], "true");
    assert_eq!(first["orderBy"], "startTime");
    for (index, (line, _)) in requests.iter().enumerate() {
        assert!(line.starts_with("GET /calendars/team%40example.test/events?"));
        let mut params = query(line);
        let token = params.remove("pageToken");
        assert_eq!(token.as_deref(), [None, Some("a +/&"), Some("b")][index]);
        assert_eq!(params, first);
    }
}

#[tokio::test]
async fn client_pagination_errors_do_not_return_partial_success() {
    for responses in [
        vec![
            (
                200,
                json!({"items":[{"id":"one"}],"nextPageToken":"repeat"}),
            ),
            (200, json!({"nextPageToken":"repeat"})),
        ],
        vec![
            (200, json!({"items":[{"id":"one"}],"nextPageToken":"next"})),
            (403, json!({"error":"denied"})),
        ],
    ] {
        let fake = Fake::new(responses).await;
        let error = fake
            .client()
            .list_events("primary", None, None, None, 25)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("repeated") || error.contains("403"),
            "{error}"
        );
        assert_eq!(fake.finish().await.len(), 2);
    }
}

#[tokio::test]
async fn empty_list_stops_without_a_token() {
    let fake = Fake::new(vec![(200, json!({"items":[],"nextPageToken":""}))]).await;
    let output = fake
        .tool()
        .execute(json!({"action":"list"}), ctx())
        .await
        .unwrap()
        .output;
    assert!(output.starts_with("No events"));
    assert_eq!(fake.finish().await.len(), 1);
}
