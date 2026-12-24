// Purpose: Check header width, alignment and changelog overrides and provide the shared mock provider.
// Invariants: Tests use a private home folder.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/header_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/changelog_box.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests/model_and_auth.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests/versions.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_header/secondary.rs
// └── crates/jcode-tui/src/tui/ui_header_helpers_01.rs
use super::*;
use crate::auth::{AuthState, AuthStatus, ProviderAuth};
use crate::message::Message;
use crate::provider::{EventStream, Provider};
use crate::tool::Registry;
use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::OnceLock;

#[path = "header_tests/versions.rs"]
mod versions;

#[path = "header_tests/model_and_auth.rs"]
mod model_and_auth;

#[test]
fn header_rows_clip_unicode_and_controls_without_losing_style() {
    let style = Style::default().fg(Color::Magenta);
    let source = vec![
        Line::from(vec![
            Span::styled("账号 👩‍💻 e\u{301} ", style),
            Span::raw("/very/long/path\nwith\ttabs and a long account email@example.com"),
        ])
        .alignment(Alignment::Left),
    ];
    for width in [0u16, 1, 2, 3, 8, 18, 40, 80] {
        let fitted = fit_header_lines(source.clone(), width);
        assert_eq!(fitted.len(), 1);
        assert!(fitted[0].width() <= usize::from(width.saturating_sub(1)));
        assert_eq!(fitted[0].alignment, Some(Alignment::Left));
        assert!(
            fitted[0]
                .spans
                .iter()
                .all(|span| !span.content.chars().any(char::is_control))
        );
        if width >= 8 {
            assert_eq!(fitted[0].spans[0].style, style);
        }
    }
}

#[test]
fn startup_header_never_adds_wraparound_rows_at_narrow_widths() {
    let app = create_test_app();
    for width in [2u16, 8, 18, 32, 40, 60, 80, 120] {
        let (mut lines, secondary) = build_header_sections(&app, width);
        lines.extend(secondary);
        for line in lines {
            let budget = usize::from(width.saturating_sub(1));
            assert!(line.width() <= budget, "width={width}: {line:?}");
            let wrapped = jcode_tui_markdown::wrap_line(line, budget);
            assert_eq!(
                wrapped.len(),
                1,
                "header must stay one visual row at width={width}"
            );
        }
    }
}

#[test]
fn changelog_override_is_cleared_after_a_render_test_panics() {
    let _lock = crate::tui::ui::render_state_test_lock();
    let panic = std::panic::catch_unwind(|| {
        let _fixture = scoped_unseen_changelog_entries_override_for_tests(vec![
            "temporary changelog entry".to_owned(),
        ]);
        assert_eq!(unseen_changelog_entries(), ["temporary changelog entry"]);
        panic!("injected render failure");
    });
    assert!(panic.is_err());
    assert!(
        unseen_changelog_entries_override()
            .lock()
            .unwrap()
            .is_none(),
        "a failed render test must not leak its changelog fixture"
    );
}

#[derive(Clone, Default)]
struct MockProvider {
    serverless: bool,
    served_label: Option<&'static str>,
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(
            "Mock provider should not be used for streaming completions in ui header tests"
        ))
    }

    fn name(&self) -> &str {
        if self.serverless {
            "serverless"
        } else {
            "mock"
        }
    }

    fn model(&self) -> String {
        if self.serverless {
            "claude-opus-5-5".into()
        } else {
            "unknown".into()
        }
    }

    fn serving_oauth_account_label(&self) -> Option<String> {
        self.served_label.map(str::to_owned)
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        self.served_label
            .map(|_| jcode_provider_core::ResolvedCredential::Oauth)
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn ensure_test_jcode_home_if_unset() {
    static TEST_HOME: OnceLock<std::path::PathBuf> = OnceLock::new();

    if jcode_env::var_os("JCODE_HOME").is_some() {
        return;
    }

    let path = TEST_HOME.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("jcode-test-home-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&path);
        path
    });
    crate::env::set_var("JCODE_HOME", path);
}

fn create_test_app() -> crate::tui::app::App {
    ensure_test_jcode_home_if_unset();

    let provider: Arc<dyn Provider> = Arc::new(MockProvider::default());
    let rt = tokio::runtime::Runtime::new().expect("test runtime");
    let registry = rt.block_on(Registry::new(provider.clone()));
    crate::tui::app::App::new_for_test_harness(provider, registry)
}

#[test]
fn serverless_header_only_marks_an_identified_gateway_account() {
    ensure_test_jcode_home_if_unset();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for served_label in [None, Some("failover")] {
        let provider: Arc<dyn Provider> = Arc::new(MockProvider {
            serverless: true,
            served_label,
        });
        let registry = rt.block_on(Registry::new(provider.clone()));
        let app = crate::tui::app::App::new_for_test_harness(provider, registry);
        assert_eq!(app.startup_oauth_account_label().as_deref(), served_label);
        assert_eq!(
            router_provider_name(&app) != "serverless",
            served_label.is_some()
        );
        let header = rendered_header_lines(&app, 120).join("\n");
        assert_eq!(
            header.contains("oauth:"),
            served_label.is_some(),
            "{header}"
        );
    }
}

#[test]
fn left_aligned_mode_keeps_persistent_header_left_aligned() {
    let mut app = create_test_app();
    app.set_centered(false);

    let lines = build_persistent_header(&app, 80);
    let non_empty: Vec<&Line<'_>> = lines
        .iter()
        .filter(|line| !line.spans.iter().all(|span| span.content.trim().is_empty()))
        .collect();

    assert!(!non_empty.is_empty(), "expected persistent header lines");
    assert!(
        non_empty
            .iter()
            .all(|line| line.alignment == Some(Alignment::Left)),
        "persistent header should be left aligned: {non_empty:?}"
    );
}

#[test]
fn left_aligned_mode_keeps_secondary_header_left_aligned() {
    let mut app = create_test_app();
    app.set_centered(false);

    let lines = build_header_lines(&app, 80);
    let non_empty: Vec<&Line<'_>> = lines
        .iter()
        .filter(|line| !line.spans.iter().all(|span| span.content.trim().is_empty()))
        .collect();

    assert!(!non_empty.is_empty(), "expected header detail lines");
    assert!(
        non_empty
            .iter()
            .all(|line| line.alignment == Some(Alignment::Left)),
        "header detail lines should be left aligned: {non_empty:?}"
    );
}

#[test]
fn home_is_abbreviated_only_as_a_whole_folder_name() {
    let home = jcode_env::home_dir().expect("home").display().to_string();
    for (path, expected) in [
        (home.clone(), "~".to_string()),
        (format!("{home}/work"), "~/work".to_string()),
        (format!("{home}2/work"), format!("{home}2/work")),
    ] {
        assert_eq!(super::secondary::abbreviate_home(&path), expected);
    }
}

#[test]
fn combined_header_sections_match_individual_builders() {
    let app = create_test_app();
    let (persistent, secondary) = build_header_sections(&app, 80);

    assert_eq!(persistent, build_persistent_header(&app, 80));
    assert_eq!(secondary, build_header_lines(&app, 80));
}

fn rendered_header_lines(app: &crate::tui::app::App, width: u16) -> Vec<String> {
    build_persistent_header(app, width)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect()
}
