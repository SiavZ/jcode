// Purpose: Render onboarding text and styled SVG snapshots for review and evaluation.
// Invariants: Keep image capture ignored by default and require an explicit output directory.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden/golden_screens.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── external: ratatui [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden/golden_screens.rs
// └── scripts/capture_onboarding.sh
// Golden state-space walker for the first-run onboarding welcome screen.
//
// This renders every onboarding phase to an offscreen TestBackend and captures
// the exact text the user sees. It serves two purposes:
//
//   1. A reviewable, deterministic dump of every onboarding screen (run with
//      `--nocapture` to read them), so we can verify every word of copy without
//      manually walking the live flow.
//   2. Regression guards on the exact wording / option layout of each phase.
//
// To see all rendered screens:
//   cargo test -p jcode-tui onboarding_golden -- --nocapture

// NOTE: This file is `include!`d into `crate::tui::app::tests`, which already
// imports `ExternalCli`, `OnboardingFlow`, and `OnboardingPhase` via the
// sibling `onboarding_flow.rs` include. To avoid duplicate-import errors we
// reference types through fully-qualified paths / local aliases below instead
// of adding module-level `use` statements.

/// Render the onboarding welcome screen for `app` into a fixed-size buffer and
/// return the visible text, one line per row, trailing blank rows trimmed.
fn render_onboarding_text(app: &App, width: u16, height: u16) -> String {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            crate::tui::ui::draw_onboarding_welcome_for_tests(frame, app, area);
        })
        .unwrap();

    let buffer = terminal.backend().buffer().clone();
    let mut rows: Vec<String> = Vec::with_capacity(height as usize);
    for y in 0..height {
        let mut row = String::new();
        for x in 0..width {
            row.push_str(buffer[(x, y)].symbol());
        }
        rows.push(row.trim_end().to_string());
    }
    while rows.last().map(|r| r.is_empty()).unwrap_or(false) {
        rows.pop();
    }
    rows.join("\n")
}

/// Render the onboarding screen and return its styled offscreen buffer.
fn render_onboarding_buffer(app: &App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            crate::tui::ui::draw_onboarding_welcome_for_tests(frame, app, area);
        })
        .unwrap();
    terminal.backend().buffer().clone()
}

fn svg_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn svg_color(color: ratatui::style::Color, fallback: &str) -> String {
    use ratatui::style::Color;
    match color {
        Color::Reset => fallback.to_string(),
        Color::Black => "#101419".to_string(),
        Color::Red => "#e06c75".to_string(),
        Color::Green => "#98c379".to_string(),
        Color::Yellow => "#e5c07b".to_string(),
        Color::Blue => "#61afef".to_string(),
        Color::Magenta => "#c678dd".to_string(),
        Color::Cyan => "#56b6c2".to_string(),
        Color::Gray => "#abb2bf".to_string(),
        Color::DarkGray => "#5c6370".to_string(),
        Color::LightRed => "#ff7b86".to_string(),
        Color::LightGreen => "#b4e88a".to_string(),
        Color::LightYellow => "#f2d18b".to_string(),
        Color::LightBlue => "#7fc1ff".to_string(),
        Color::LightMagenta => "#dc8cf2".to_string(),
        Color::LightCyan => "#70d7e2".to_string(),
        Color::White => "#f2f4f8".to_string(),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(index) => {
            // The onboarding palette uses named/RGB colors today. Keep indexed
            // colors deterministic if one is introduced later.
            let level = 48u8.saturating_add(index.saturating_mul(207) / 255);
            format!("#{level:02x}{level:02x}{level:02x}")
        }
    }
}

/// Serialize a ratatui TestBackend buffer as a standalone terminal-like SVG.
/// This keeps screenshot generation headless and, importantly, renders the
/// exact same state model and widget tree as the interactive onboarding flow.
fn onboarding_buffer_svg(buffer: &ratatui::buffer::Buffer) -> String {
    use ratatui::style::Modifier;
    use std::fmt::Write;

    const CELL_W: u32 = 12;
    const CELL_H: u32 = 24;
    const FONT_SIZE: u32 = 18;
    const DEFAULT_BG: &str = "#0b0f14";
    const DEFAULT_FG: &str = "#d8dee9";

    let area = buffer.area;
    let pixel_width = u32::from(area.width) * CELL_W;
    let pixel_height = u32::from(area.height) * CELL_H;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pixel_width}" height="{pixel_height}" viewBox="0 0 {pixel_width} {pixel_height}"><rect width="100%" height="100%" fill="{DEFAULT_BG}"/><g font-family="JetBrains Mono, DejaVu Sans Mono, monospace" font-size="{FONT_SIZE}px">"#
    );

    for y in 0..area.height {
        for x in 0..area.width {
            let cell = &buffer[(x, y)];
            let bg = svg_color(cell.bg, DEFAULT_BG);
            if bg != DEFAULT_BG {
                let _ = write!(
                    svg,
                    r#"<rect x="{}" y="{}" width="{CELL_W}" height="{CELL_H}" fill="{bg}"/>"#,
                    u32::from(x) * CELL_W,
                    u32::from(y) * CELL_H
                );
            }
            let symbol = cell.symbol();
            if symbol.is_empty() || symbol == " " {
                continue;
            }
            let fg = svg_color(cell.fg, DEFAULT_FG);
            let weight = if cell.modifier.contains(Modifier::BOLD) {
                "bold"
            } else {
                "normal"
            };
            let opacity = if cell.modifier.contains(Modifier::DIM) {
                "0.62"
            } else {
                "1"
            };
            let decoration = if cell.modifier.contains(Modifier::UNDERLINED) {
                "underline"
            } else {
                "none"
            };
            let _ = write!(
                svg,
                r#"<text x="{}" y="{}" fill="{fg}" font-weight="{weight}" opacity="{opacity}" text-decoration="{decoration}" xml:space="preserve">{}</text>"#,
                u32::from(x) * CELL_W,
                u32::from(y) * CELL_H + 19,
                svg_escape(symbol)
            );
        }
    }
    svg.push_str("</g></svg>");
    svg
}

fn write_onboarding_svg(
    output_dir: &std::path::Path,
    filename: &str,
    app: &App,
    width: u16,
    height: u16,
) {
    let buffer = render_onboarding_buffer(app, width, height);
    std::fs::write(output_dir.join(filename), onboarding_buffer_svg(&buffer)).unwrap();
}

/// Render the FULL app frame (welcome card, overlays, transcript, composer)
/// exactly as the live TUI draws it, and write it as an SVG artifact.
fn write_full_frame_svg(
    output_dir: &std::path::Path,
    filename: &str,
    app: &App,
    width: u16,
    height: u16,
) {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, app as &dyn crate::tui::TuiState))
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    std::fs::write(output_dir.join(filename), onboarding_buffer_svg(&buffer)).unwrap();
}

/// Force the app into a specific onboarding phase, bypassing the on-disk
/// new-user heuristic.
fn app_in_phase(phase: OnboardingPhase) -> App {
    let mut app = create_test_app();
    let mut flow = OnboardingFlow::begin();
    flow.phase = phase;
    app.onboarding_flow = Some(flow);
    app
}

fn dump(title: &str, text: &str) {
    println!("\n========== {title} ==========");
    println!("{text}");
    println!("==========================================");
}

/// Generate a reviewable image for every state in the onboarding graph
/// (`onboarding_graph.rs`), rendered through the exact widget tree the live
/// flow uses. Welcome-card states render via the onboarding welcome layout;
/// picker-overlay and session states render the FULL app frame via
/// `ui::draw`. Ignored during normal test runs because it writes artifacts.
/// `scripts/capture_onboarding.sh` is the supported entry point.
#[test]
#[ignore = "artifact generator; run scripts/capture_onboarding.sh"]
fn onboarding_import_happy_path_images() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::{ImportReview, SummaryPill};

    let output_dir = jcode_env::var_os("JCODE_ONBOARDING_SCREENSHOT_DIR")
        .map(std::path::PathBuf::from)
        .expect("JCODE_ONBOARDING_SCREENSHOT_DIR must be set");
    std::fs::create_dir_all(&output_dir).unwrap();

    let width = 110;
    let height = 38;

    let many_candidates = || {
        vec![
            ExternalAuthReviewCandidate::fixture(
                "OpenRouter/API-key providers",
                "OpenCode auth.json",
            ),
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "pi auth.json"),
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
            ExternalAuthReviewCandidate::fixture("Gemini", "Gemini CLI"),
            ExternalAuthReviewCandidate::fixture("GitHub Copilot", "GitHub Copilot CLI hosts.json"),
            ExternalAuthReviewCandidate::fixture("Cursor", "Cursor auth.json"),
        ]
    };

    // ---- login_openai: fresh install, nothing importable detected ----
    {
        let app = app_in_phase(OnboardingPhase::LoginOpenAi {
            choice: crate::tui::OnboardingLoginChoice::OpenAi,
        });
        write_onboarding_svg(&output_dir, "login-openai.svg", &app, width, height);
    }

    // ---- login_import: detected-logins summary, Import preselected ----
    {
        let mut review = ImportReview::new(many_candidates()).unwrap();
        review.focus_summary_pill(SummaryPill::Continue);
        let app = app_in_phase(OnboardingPhase::Login {
            import: Some(review),
        });
        write_onboarding_svg(&output_dir, "login-import.svg", &app, width, height);
    }

    // ---- login_import (choose mode): per-login yes/no checkbox list ----
    {
        let mut review = ImportReview::new(many_candidates()).unwrap();
        review.enter_choose_mode();
        let app = app_in_phase(OnboardingPhase::Login {
            import: Some(review),
        });
        write_onboarding_svg(&output_dir, "login-import-choose.svg", &app, width, height);
    }

    // ---- login_import (telemetry sub-page) ----
    {
        let mut review = ImportReview::new(many_candidates()).unwrap();
        review.focus_summary_pill(SummaryPill::Telemetry);
        review.open_telemetry();
        let app = app_in_phase(OnboardingPhase::Login {
            import: Some(review),
        });
        write_onboarding_svg(
            &output_dir,
            "login-import-telemetry.svg",
            &app,
            width,
            height,
        );
    }

    // ---- import committed, async import running (transient progress card) ----
    {
        let mut app = app_in_phase(OnboardingPhase::Login { import: None });
        app.onboarding_import_in_progress = Some(std::time::Instant::now());
        write_onboarding_svg(&output_dir, "login-importing.svg", &app, width, height);
    }

    // ---- login_recovery: nothing imported, manual provider pick ----
    {
        let app = app_in_phase(OnboardingPhase::Login { import: None });
        write_onboarding_svg(&output_dir, "login-recovery.svg", &app, width, height);
    }

    // ---- login_failed: classified failure with actionable recovery ----
    {
        let mut app = app_in_phase(OnboardingPhase::Login { import: None });
        app.onboarding_import_error = Some("the OAuth flow did not complete".to_string());
        write_onboarding_svg(&output_dir, "login-failed.svg", &app, width, height);
    }

    // ---- cred_rejected: a permanently rejected saved credential ----
    {
        let mut app = app_in_phase(OnboardingPhase::Login { import: None });
        app.onboarding_import_error = Some("the saved credential was rejected".to_string());
        write_onboarding_svg(&output_dir, "cred-rejected.svg", &app, width, height);
    }

    // ---- continue_prompt (legacy): resume an external CLI session ----
    {
        let app = app_in_phase(OnboardingPhase::ContinuePrompt {
            cli: ExternalCli::Codex,
            yes_highlighted: true,
            shown_at: std::time::Instant::now(),
        });
        write_onboarding_svg(&output_dir, "continue-prompt.svg", &app, width, height);
    }

    // ---- start_choice: the action-only picker overlay (full frame) ----
    {
        let mut app = create_test_app();
        app.onboarding_preview_mode = true;
        app.onboarding_flow = Some(OnboardingFlow {
            phase: OnboardingPhase::StartChoice {
                shown_at: std::time::Instant::now(),
            },
        });
        app.onboarding_open_start_choice();
        write_full_frame_svg(&output_dir, "start-choice.svg", &app, width, height);
    }

    // ---- suggestions: the resting new-session welcome with prompt cards ----
    // The suggestion cards only render when some provider is authenticated
    // (otherwise the welcome collapses to "Log in to get started"), so give
    // the app a synthetic API-key credential for these two session renders.
    crate::env::set_var("OPENROUTER_API_KEY", "sk-or-fixture-for-screenshots");
    crate::auth::AuthStatus::invalidate_cached_status();
    {
        let mut app = create_test_app();
        app.onboarding_preview_mode = true;
        app.onboarding_flow = Some(OnboardingFlow {
            phase: OnboardingPhase::Suggestions,
        });
        write_full_frame_svg(&output_dir, "suggestions.svg", &app, width, height);
    }

    // ---- done (review turn): the suggested architecture review accepted ----
    {
        let _lock = crate::tui::ui::render_state_test_lock();
        // The full frame includes the "Updates" box when the machine running
        // the generator has unseen changelog entries, which makes the artifact
        // depend on developer-local state. Force it empty for determinism.
        let _fixture =
            crate::tui::ui::header::scoped_unseen_changelog_entries_override_for_tests(Vec::new());
        // The git info widget would otherwise capture the live ahead/behind and
        // dirty counts of the repo the generator runs in. Pin it to a clean
        // fixture branch. (The version label is compile-time build meta, which
        // is deterministic for a given checkout and expected to advance.)
        crate::tui::app::helpers::seed_git_info_cache_for_tests(Some(
            crate::tui::info_widget::GitInfo {
                branch: "main".to_string(),
                modified: 0,
                staged: 0,
                untracked: 0,
                ahead: 0,
                behind: 0,
                dirty_files: Vec::new(),
                dirty_total: 0,
                ..Default::default()
            },
        ));
        let mut app = create_test_app();
        // The header shows a randomly drawn session mascot ("client: Goat 🐐"),
        // which would make the artifact differ run to run. Pin it.
        app.session.short_name = Some("sauropod".to_string());
        let prompt =
            App::onboarding_recent_project_review_prompt(std::path::Path::new("~/projects/my-app"));
        app.push_display_message(DisplayMessage::user(prompt));
        app.is_processing = true;
        write_full_frame_svg(&output_dir, "review-turn.svg", &app, width, height);
    }
    crate::env::remove_var("OPENROUTER_API_KEY");
    crate::auth::AuthStatus::invalidate_cached_status();

    println!("wrote onboarding images to {}", output_dir.display());
}

#[path = "onboarding_golden/golden_screens.rs"]
mod golden_screens;
