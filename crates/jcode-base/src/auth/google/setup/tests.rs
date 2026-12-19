// Purpose: Check console links, project IDs, client formats, download selection and error summaries.
// Invariants: Use local fixtures and ignore older or invalid downloads during discovery.
// Outbound module/file tree:
// crates/jcode-base/src/auth/google/setup/tests.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/setup.rs
// ├── external: regex [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

const DESKTOP_JSON: &str = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","project_id":"jcode-123456","auth_uri":"https://accounts.google.com/o/oauth2/auth","client_secret":"GOCSPX-x","redirect_uris":["http://localhost"]}}"#;

#[test]
fn enable_url_lists_all_selected_apis_with_project() {
    let url = enable_apis_url(
        &[GoogleService::Gmail, GoogleService::Calendar],
        Some("jcode-123456"),
    );
    assert_eq!(
        url,
        "https://console.cloud.google.com/flows/enableapi?apiid=gmail.googleapis.com,calendar-json.googleapis.com&project=jcode-123456"
    );
    assert!(!enable_apis_url(&[GoogleService::Gmail], None).contains("project="));
}

#[test]
fn console_links_preselect_project() {
    assert_eq!(
        create_client_url(Some("p-1")),
        "https://console.cloud.google.com/auth/clients/create?project=p-1"
    );
    assert_eq!(
        audience_url(None),
        "https://console.cloud.google.com/auth/audience"
    );
}

#[test]
fn project_ids_match_gclouds_create_validator() {
    // Exact validator from gcloud 587 surface/projects/create.py
    // (RegexpValidator anchors the whole value), plus the API's
    // no-trailing-hyphen rule from the non-default-universe pattern.
    let gcloud = regex::Regex::new(r"^[a-z][a-z0-9-]{5,29}$").unwrap();
    let names = [
        "jcode",
        "J",
        "9",
        "a-b",
        "My  Project!!",
        "ünïcode",
        "-x-",
        "",
        "abcdefghijklmnopqrstuvwxyz0123456789",
    ];
    for name in names {
        for suffix in [0, 7, 42, 999_999, 1_000_000, u32::MAX] {
            let id = suggest_project_id(name, suffix);
            assert!(gcloud.is_match(&id), "{name:?} -> {id}");
            assert!(!id.ends_with('-'), "{name:?} -> {id}");
        }
    }
}

#[test]
fn project_ids_are_valid() {
    for (name, suffix) in [
        ("jcode", 42),
        ("My Project!!", 999_999),
        ("9lives", 1),
        (&"x".repeat(60)[..], 123),
    ] {
        let id = suggest_project_id(name, suffix);
        assert!((6..=30).contains(&id.len()), "{id}");
        assert!(id.starts_with(|c: char| c.is_ascii_lowercase()), "{id}");
        assert!(!id.ends_with('-'), "{id}");
        assert!(!id.contains("--"), "{id}");
        assert!(
            id.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{id}"
        );
    }
    assert_eq!(suggest_project_id("jcode", 42), "jcode-000042");
}

#[test]
fn parses_desktop_and_web_clients() {
    let parsed = parse_client_json(DESKTOP_JSON).unwrap();
    assert!(parsed.desktop);
    assert_eq!(parsed.project_id.as_deref(), Some("jcode-123456"));
    assert_eq!(parsed.credentials.client_secret, "GOCSPX-x");

    let web = DESKTOP_JSON.replace("installed", "web");
    assert!(!parse_client_json(&web).unwrap().desktop);

    assert!(parse_client_json("{}").is_err());
    assert!(parse_client_json(r#"{"installed":{"client_id":"bad","client_secret":"s"}}"#).is_err());
}

#[test]
fn finds_newest_valid_client_json_since_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("client_secret_old.json");
    std::fs::write(&old, DESKTOP_JSON).unwrap();
    std::fs::write(dir.path().join("client_secret_bad.json"), "not json").unwrap();
    std::fs::write(dir.path().join("other.json"), DESKTOP_JSON).unwrap();
    let dirs = vec![dir.path().to_path_buf()];

    let (path, _) = find_client_json(&dirs, None).unwrap();
    assert_eq!(path, old);

    let future = SystemTime::now() + Duration::from_secs(3600);
    assert!(find_client_json(&dirs, Some(future)).is_none());
}

#[test]
fn wait_returns_none_on_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let found = wait_for_client_json(
        &[dir.path().to_path_buf()],
        SystemTime::now(),
        Duration::from_millis(0),
        || true,
    );
    assert!(found.is_none());
}

#[test]
fn gcloud_error_summary_keeps_headline() {
    // Verbatim from gcloud 587.0.0 `projects create` while signed out.
    let real = "WARNING: some noise\nERROR: (gcloud.projects.create) You do not currently have an active account selected.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nIf you have already logged in with a different account, run:\n\n  $ gcloud config set account ACCOUNT\n\nto select an already authenticated account to use.\n";
    let summary = summarize_gcloud_error(real);
    assert!(
        summary.starts_with("ERROR: (gcloud.projects.create)"),
        "{summary}"
    );
    assert!(summary.contains("gcloud auth login"), "{summary}");
    assert!(!summary.contains("WARNING"), "{summary}");
    assert_eq!(summarize_gcloud_error("plain failure"), "plain failure");
}

#[test]
fn detects_expired_grant_errors() {
    assert!(looks_like_expired_grant(
        r#"Google token refresh failed: {"error": "invalid_grant", "error_description": "Token has been expired or revoked."}"#
    ));
    assert!(!looks_like_expired_grant("network unreachable"));
}
