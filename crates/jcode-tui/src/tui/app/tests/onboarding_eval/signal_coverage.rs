// Purpose: Probe welcome and provider picker surfaces for features missing from the scoring registry.
// Invariants: Every visible feature needs an owner and unscored signals require an explanation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

/// Layer C: detect which feature classes a rendered screen actually contains.
fn detect_feature_classes(text: &str) -> Vec<FeatureClass> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    if text.contains("( Yes )") || (text.contains("Yes") && text.contains("No")) {
        found.push(FeatureClass::InteractiveOptions);
    }
    // A countdown: "auto-selects in 12s" / "in 60s" / "automatically in 9s".
    if lower.contains("auto-selects in") || lower.contains("automatically in") {
        found.push(FeatureClass::Countdown);
    }
    // A numbered list, or a multi-row selectable list (the provider picker's
    // boxed rows with a "▸" selection caret over several entries).
    if text.contains("[1]")
        || lower.contains("press 1-")
        || (text.contains('▸') && text.matches("setup").count() >= 2)
    {
        found.push(FeatureClass::List);
    }
    // A typed command.
    if text.contains('/')
        && (lower.contains("/login") || lower.contains("/model") || lower.contains("type /"))
    {
        found.push(FeatureClass::Command);
    }
    // A free-text input / filter field: the provider picker shows a status line
    // and a row of selectable PROVIDER/ACTION columns you type to filter; the
    // boxed header "ITEM ... ACTION" plus the "1>" composer prompt is the typed
    // entry affordance the user can fall through to.
    if text.contains("ITEM") && lower.contains("provider") && lower.contains("action") {
        found.push(FeatureClass::InputField);
    }
    if found.is_empty() {
        found.push(FeatureClass::None);
    }
    found
}

/// Layer C probe surfaces: every welcome screen PLUS the provider-login picker.
/// The picker is a real onboarding surface the welcome card alone never renders
/// (a long selectable List with a type-to-filter InputField and Command
/// affordances), so structural ownership must see it. Kept separate from
/// `all_welcome_screen_texts` because the picker's terse list chrome is not
/// readable "prose" and would skew the per-screen prose rubrics.
fn all_probe_surface_texts() -> Vec<(&'static str, String)> {
    let mut out = all_welcome_screen_texts();
    out.push(("LoginPicker", render_login_picker_overlay_text()));
    out
}

/// Drive the real app into the open provider-login picker and render the FULL
/// app frame (welcome card + inline picker overlay) to text.
pub(super) fn render_login_picker_overlay_text() -> String {
    use crossterm::event::KeyCode;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = create_test_app();
    app.onboarding_flow = None;
    app.begin_onboarding_flow_at_login();
    if let Some(flow) = app.onboarding_flow.as_mut() {
        flow.phase = OnboardingPhase::Login { import: None };
    }
    // Enter opens the inline provider picker from the recovery screen.
    app.handle_onboarding_continue_prompt_key(KeyCode::Enter);

    let backend = TestBackend::new(90, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, &app as &dyn crate::tui::TuiState))
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    let mut rows: Vec<String> = Vec::new();
    for y in 0..36u16 {
        let mut row = String::new();
        for x in 0..90u16 {
            row.push_str(buffer[(x, y)].symbol());
        }
        rows.push(row.trim_end().to_string());
    }
    rows.join("\n")
}

#[test]
fn signal_coverage_scorecard() {
    with_temp_jcode_home(|| {
        let registry = signal_registry();
        let scored: Vec<&SignalSpec> = registry
            .iter()
            .filter(|s| s.status == SignalStatus::Scored)
            .collect();
        let deferred: Vec<&SignalSpec> = registry
            .iter()
            .filter(|s| s.status == SignalStatus::Deferred)
            .collect();
        let rejected: Vec<&SignalSpec> = registry
            .iter()
            .filter(|s| s.status == SignalStatus::Rejected)
            .collect();

        // ---- Layer B metric: scored coverage over the acknowledged-relevant
        // universe (Scored + Deferred; Rejected is out of scope by design). ----
        let relevant = scored.len() + deferred.len();
        let scored_coverage = (scored.len() as f64 / relevant as f64) * 100.0;

        // ---- Layer C: every feature class present on a real screen must be
        // owned by at least one Scored signal. ----
        let owned: std::collections::HashSet<FeatureClass> = scored
            .iter()
            .map(|s| s.owns_feature)
            .filter(|f| *f != FeatureClass::None)
            .collect();
        let screens = all_probe_surface_texts();
        let mut unowned: Vec<(String, FeatureClass)> = Vec::new();
        let mut present: std::collections::HashSet<FeatureClass> = std::collections::HashSet::new();
        for (label, text) in &screens {
            for fc in detect_feature_classes(text) {
                if fc == FeatureClass::None {
                    continue;
                }
                present.insert(fc);
                if !owned.contains(&fc) {
                    unowned.push((label.to_string(), fc));
                }
            }
        }
        let feature_coverage = if present.is_empty() {
            100.0
        } else {
            let covered = present.iter().filter(|fc| owned.contains(fc)).count();
            (covered as f64 / present.len() as f64) * 100.0
        };

        // ---- Report ----
        println!("\n============ SIGNAL COVERAGE ============");
        println!("-- Layer A: registry ({} signals) --", registry.len());
        println!("{:<22} {:<9} rationale", "signal", "status");
        for s in &registry {
            let st = match s.status {
                SignalStatus::Scored => "SCORED",
                SignalStatus::Deferred => "deferred",
                SignalStatus::Rejected => "rejected",
            };
            println!("{:<22} {:<9} {}", s.name, st, s.rationale);
        }
        println!("\n-- Layer B: coverage metrics --");
        println!("scored signals     : {}", scored.len());
        println!("deferred (known)   : {}", deferred.len());
        println!("rejected (scope)   : {}", rejected.len());
        println!(
            "scored coverage    : {scored_coverage:.0}% of acknowledged-relevant ({}/{})",
            scored.len(),
            relevant
        );
        println!("\n-- Layer C: on-screen feature ownership --");
        println!("feature classes present : {:?}", present);
        println!("feature classes owned   : {:?}", owned);
        println!("feature coverage        : {feature_coverage:.0}%");
        if !unowned.is_empty() {
            println!("UNOWNED (new dimension!) : {unowned:?}");
        }
        // Composite signal-coverage score: weight on-screen feature ownership
        // (the completeness tripwire) and the declared scored ratio.
        let signal_coverage = feature_coverage * 0.6 + scored_coverage * 0.4;
        println!("\nSIGNAL-COVERAGE SCORE : {signal_coverage:.1} / 100");
        println!("========================================\n");

        // ---- Guards ----
        // Every on-screen feature class must be owned. This is the tripwire: a
        // new visible dimension with no signal fails CI until someone scores it
        // or registers it (as Scored owning that class).
        assert!(
            unowned.is_empty(),
            "on-screen feature classes with no owning signal: {unowned:?} -- add a signal to the registry"
        );
        // Deferred/Rejected signals must carry a non-empty rationale (no silent
        // omission).
        for s in registry.iter().filter(|s| s.status != SignalStatus::Scored) {
            assert!(
                !s.rationale.trim().is_empty(),
                "signal '{}' is not scored but has no rationale",
                s.name
            );
        }
        // We must actually score a majority of acknowledged-relevant signals.
        assert!(
            scored_coverage >= 60.0,
            "scored coverage regressed below 60%: {scored_coverage:.0}%"
        );
    });
}
