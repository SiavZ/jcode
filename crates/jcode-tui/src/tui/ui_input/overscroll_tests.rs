// Purpose: Check overscroll facts and their fitting at narrow and wide widths.
// Invariants: Measure terminal cells instead of characters.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/overscroll_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// └── crates/jcode-tui/src/tui/ui_input.rs
use super::*;

#[test]
fn overscroll_directory_transition_only_shows_real_moves() {
    assert_eq!(
        overscroll_directory_transition(None, Some("/a/start")),
        Some("/a/start".into())
    );
    assert_eq!(
        overscroll_directory_transition(Some("/a/start/"), Some("/a/start")),
        Some("/a/start".into())
    );
    assert_eq!(
        overscroll_directory_transition(Some("/a/start"), Some("/b/current")),
        Some("/a/start → /b/current".into())
    );
    assert_eq!(
        overscroll_directory_transition(Some("/a/start"), None),
        None
    );
    assert_eq!(
        overscroll_directory_transition(Some("/"), Some("/b")),
        Some("/ → /b".into())
    );
    assert_eq!(
        overscroll_directory_transition(Some("/one/a/b"), Some("/two/a/b")),
        Some("/one/a/b → /two/a/b".into())
    );
}

#[test]
fn overscroll_directory_transition_fits_unicode_terminal_widths() {
    let data = crate::tui::info_widget::InfoWidgetData {
        original_working_dir: Some("/projects/起点".into()),
        working_dir: Some("/projects/現在".into()),
        ..Default::default()
    };
    let wide = preview_overscroll_line(&data, 100);
    let text = wide
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert!(text.contains("/projects/起点 → /projects/現在"), "{text}");
    for width in 0..80 {
        assert!(preview_overscroll_line(&data, width).width() <= width as usize);
    }
}

#[test]
fn overscroll_merges_cloud_machine_with_dir_and_fits_narrow() {
    let text =
        |spans: &[Span<'static>]| spans.iter().map(|s| s.content.as_ref()).collect::<String>();
    let facts = OverscrollFacts {
        account: None,
        machine: Some("jcode-cloud".into()),
        dir: Some("~/jcode".into()),
        branch: None,
        git: None,
        context: None,
        cost: None,
        account_remaining: None,
        auth: None,
        provider: None,
        model: Some("Opus".into()),
        effort: None,
    };
    let (wide, _) = overscroll_fit_facts(&facts, 80);
    assert_eq!(text(&wide), "☁ jcode-cloud:~/jcode Opus");
    let (narrow, fit) = overscroll_fit_facts(&facts, 14);
    assert!(fit);
    assert_eq!(text(&narrow), "☁ ~/jcode Opus");
    let (tiny, _) = overscroll_fit_facts(&facts, 12);
    assert_eq!(text(&tiny), "☁ jcode Opus");
    let local = OverscrollFacts {
        machine: None,
        ..facts
    };
    let (spans, _) = overscroll_fit_facts(&local, 80);
    assert!(!text(&spans).contains('☁'));
}

#[test]
fn overscroll_context_shows_small_bar_and_counts_and_compacts_when_narrow() {
    let facts = OverscrollFacts {
        account: None,
        machine: None,
        dir: Some("~/jcode".into()),
        branch: None,
        git: None,
        context: Some((74_000, 256_000)),
        cost: None,
        account_remaining: None,
        auth: None,
        provider: None,
        model: Some("Opus".into()),
        effort: None,
    };
    for width in [16, 40, 200] {
        let (spans, fits) = overscroll_fit_facts(&facts, width);
        let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
        assert!(fits, "{width}: {text}");
        assert!(text.contains("29%"), "{width}: {text}");
        if width >= 40 {
            assert!(text.contains("74k/256k ▰▱▱▱ 29% used"), "{width}: {text}");
        } else {
            assert!(!text.contains("74k"), "{width}: {text}");
            assert!(!text.contains('▰') && !text.contains('▱'));
        }
    }
    for (used, limit, expected, color) in [
        (0, 0, "0%", rgb(100, 200, 100)),
        (50, 100, "50%", rgb(255, 200, 100)),
        (80, 100, "80%", rgb(255, 100, 100)),
        (200, 100, "100%", rgb(255, 100, 100)),
    ] {
        let span = overscroll_context_percentage(used, limit);
        assert_eq!(span.content, expected);
        assert_eq!(span.style.fg, Some(color));
    }
}

#[test]
fn overscroll_cost_distinguishes_free_estimated_and_incomplete_usage() {
    use crate::tui::info_widget::{AuthMethod, InfoWidgetData, UsageInfo, UsageProvider};

    for (available, tokens_partial, total_cost, estimated_output_cost, expected) in [
        (true, false, 0.0, 0.0, "$0.0000 est."),
        (true, false, 0.00001, 0.0, "<$0.0001 est."),
        (true, false, 1.25, 0.0, "$1.2500 est."),
        (true, false, 1.25, 0.5, "~$1.7500 est."),
        (false, false, 0.0, 0.0, "price unknown"),
        (false, false, 1.25, 0.5, "price unknown"),
        (false, true, 1.25, 0.5, "partial tokens"),
        (true, true, 1.25, 0.0, "partial tokens"),
        (true, false, -1.0, 0.0, "price unknown"),
        (true, false, f32::NAN, 0.0, "price unknown"),
        (true, false, 1.25, f32::INFINITY, "price unknown"),
    ] {
        let data = InfoWidgetData {
            provider_name: Some("模型".into()),
            auth_method: AuthMethod::ApiKey,
            usage_info: Some(UsageInfo {
                provider: UsageProvider::CostBased,
                input_tokens: 123,
                output_tokens: 45,
                available,
                tokens_partial,
                total_cost,
                estimated_output_cost,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(overscroll_cost(&data).as_deref(), Some(expected));
        assert!(
            preview_overscroll_line(&data, 80)
                .to_string()
                .contains(expected)
        );
        for width in 0..=40 {
            let line = preview_overscroll_line(&data, width);
            assert!(line.width() <= usize::from(width), "width={width}: {line}");
            let text = line.to_string();
            // A narrow line may drop the cost, but never its estimate marker alone.
            if text.contains('$') {
                assert!(expected.contains('$') && text.contains(expected), "{text}");
            }
        }
    }
}

#[test]
fn overscroll_account_remaining_uses_available_matching_subscription_limits() {
    use crate::tui::info_widget::{AuthMethod, InfoWidgetData, UsageInfo, UsageProvider};
    let mut data = InfoWidgetData::default();
    assert_eq!(overscroll_account_remaining(&data), None);
    data.auth_method = AuthMethod::OpenAIOAuth;
    data.usage_info = Some(UsageInfo {
        provider: UsageProvider::OpenAI,
        available: true,
        five_hour: 0.25,
        seven_day: 0.60,
        ..Default::default()
    });
    assert_eq!(overscroll_account_remaining(&data), Some(40));
    data.usage_info.as_mut().unwrap().spark = Some(0.8);
    assert_eq!(overscroll_account_remaining(&data), Some(20));
    data.usage_info.as_mut().unwrap().available = false;
    assert_eq!(overscroll_account_remaining(&data), None);
    data.usage_info.as_mut().unwrap().limit_reached = true;
    assert_eq!(overscroll_account_remaining(&data), Some(0));
    data.auth_method = AuthMethod::OpenAIApiKey;
    assert_eq!(overscroll_account_remaining(&data), None);
    data.auth_method = AuthMethod::AnthropicOAuth;
    assert_eq!(overscroll_account_remaining(&data), None);
    let info = data.usage_info.as_mut().unwrap();
    info.provider = UsageProvider::Anthropic;
    info.available = true;
    info.limit_reached = false;
    info.spark = None;
    assert_eq!(overscroll_account_remaining(&data), Some(40));
    data.usage_info.as_mut().unwrap().five_hour = f32::NAN;
    assert_eq!(overscroll_account_remaining(&data), None);
}

#[test]
fn overscroll_context_formats_small_and_large_token_counts() {
    for (tokens, expected) in [
        (0, "0"),
        (999, "999"),
        (1_234, "1.2k"),
        (74_000, "74k"),
        (256_000, "256k"),
        (1_000_000, "1.0M"),
    ] {
        assert_eq!(overscroll_format_tokens(tokens), expected);
    }
}

#[test]
fn swarm_effort_model_status_uses_shared_label() {
    assert_eq!(
        overscroll_short_reasoning("swarm"),
        Some(crate::tui::app::effort_display_label("swarm"))
    );
    assert_eq!(overscroll_short_reasoning(" high "), Some("high"));
    assert_eq!(overscroll_short_reasoning(" "), None);
}

#[test]
fn overscroll_provider_display_is_credential_neutral() {
    // The credential (OAuth vs API key) is reported by the adjacent auth
    // chip from canonical resolution; the provider name must not bake in a
    // credential or the two can contradict (e.g. "Claude OAuth · API key").
    assert_eq!(overscroll_provider_display("claude"), "Claude");
    assert_eq!(overscroll_provider_display("anthropic"), "Anthropic");
    assert!(!overscroll_provider_display("claude").contains("OAuth"));
    assert!(!overscroll_provider_display("anthropic").contains("API"));
}

#[test]
fn overscroll_omits_duplicate_trailing_effort_suffix_but_keeps_swarm() {
    let mut facts = OverscrollFacts {
        account: None,
        machine: None,
        dir: None,
        branch: None,
        git: None,
        context: None,
        cost: None,
        account_remaining: None,
        auth: None,
        provider: Some("Antigravity".to_string()),
        model: Some("Gemini 4 Neon Low".to_string()),
        effort: Some("low".to_string()),
    };
    let (spans, _) = overscroll_fit_facts(&facts, 80);
    let rendered: String = spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        rendered.contains("Gemini 4 Neon Low") && !rendered.contains("Gemini 4 Neon Low low"),
        "expected no duplicate effort suffix, got: {rendered}"
    );

    facts.effort = Some("medium".to_string());
    let (mismatched_spans, _) = overscroll_fit_facts(&facts, 80);
    let mismatched_rendered: String = mismatched_spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(
        mismatched_rendered.contains("Gemini 4 Neon Low")
            && !mismatched_rendered.contains("Gemini 4 Neon Low medium"),
        "expected no conflicting effort suffix on effort-named model, got: {mismatched_rendered}"
    );

    facts.effort = overscroll_short_reasoning("swarm").map(str::to_string);
    let (swarm_spans, _) = overscroll_fit_facts(&facts, 80);
    let swarm_rendered: String = swarm_spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        swarm_rendered.contains("Gemini 4 Neon Low")
            && swarm_rendered.contains(crate::tui::app::effort_display_label("swarm")),
        "expected swarm effort label to remain visible, got: {swarm_rendered}"
    );
}

#[test]
fn overscroll_route_outlives_optional_facts_at_every_width() {
    use crate::tui::info_widget::{AuthMethod, InfoWidgetData};
    for (provider, method, route) in [
        (
            "serverless",
            AuthMethod::OpenAIApiKey,
            "API key OpenAI GPT-6.3 Astra",
        ),
        (
            "openai",
            AuthMethod::OpenAIOAuth,
            "OAuth OpenAI GPT-6.3 Astra",
        ),
        (
            "openrouter",
            AuthMethod::OpenRouterApiKey,
            "API key OpenRouter GPT-6.3 Astra",
        ),
    ] {
        let data = InfoWidgetData {
            provider_name: Some(provider.into()),
            model: Some("gpt-6.3-astra".into()),
            reasoning_effort: Some("persistent".into()),
            working_dir: Some(format!("/home/test/{}", "界".repeat(64))),
            auth_method: method,
            ..Default::default()
        };
        for width in 0..=100u16 {
            let line = preview_overscroll_line(&data, width);
            assert!(line.width() <= width as usize, "{width}: {line}");
            if width as usize >= route.len() {
                assert!(line.to_string().contains(route), "{width}: {line}");
            } else if width >= 20 {
                assert!(line.to_string().contains("GPT"), "{width}: {line}");
            }
        }
    }
    assert_eq!(overscroll_truncate_label("界界界", 5), "界界…");
}

#[test]
fn overscroll_git_branch_is_cut_by_terminal_cells() {
    use crate::tui::info_widget::{GitInfo, InfoWidgetData};
    use unicode_width::UnicodeWidthStr;
    for branch in ["界".repeat(30), "b".repeat(30)] {
        let data = InfoWidgetData {
            git_info: Some(GitInfo {
                branch,
                ..Default::default()
            }),
            ..Default::default()
        };
        let label = super::overscroll_facts::overscroll_git_branch(&data).unwrap();
        assert!(label.width() <= 25, "{label}");
        assert!(label.ends_with('…'), "{label}");
    }
}
