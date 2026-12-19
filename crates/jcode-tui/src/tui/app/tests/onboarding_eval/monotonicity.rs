// Purpose: Vary individual onboarding signals against fixed synthetic baselines.
// Invariants: Worsening one signal must never improve its tier score.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
use super::*;

// ---- Property 1: monotonicity ----

#[test]
fn meta_tier1_is_monotonic_in_each_signal() {
    let base = pm(1, 1, 2, true);
    let base_s = tier1_path_score(&base);
    // More keystrokes -> not higher.
    assert!(tier1_path_score(&pm(2, 1, 2, true)) <= base_s, "keystrokes");
    // More decisions -> not higher.
    assert!(tier1_path_score(&pm(1, 2, 2, true)) <= base_s, "decisions");
    // More screens -> not higher.
    assert!(tier1_path_score(&pm(1, 1, 3, true)) <= base_s, "screens");
    // Failing to reach ready -> not higher.
    assert!(tier1_path_score(&pm(1, 1, 2, false)) <= base_s, "ready");
    // The perfect path (0/0/1/ready) is the unique maximum.
    assert!(
        tier1_path_score(&pm(0, 0, 1, true)) >= base_s,
        "best is best"
    );
}

#[test]
fn meta_tier3_is_monotonic_in_each_signal() {
    let base = sm(60, true, true, true);
    let base_s = tier3_screen_score(&base);
    // More words -> not higher.
    assert!(
        tier3_screen_score(&sm(120, true, true, true)) <= base_s,
        "words"
    );
    // Inconsistent key hint -> not higher.
    assert!(
        tier3_screen_score(&sm(60, true, false, true)) <= base_s,
        "keyhint"
    );
    // Losing the escape hatch -> not higher.
    assert!(
        tier3_screen_score(&sm(60, true, true, false)) <= base_s,
        "escape"
    );
}

#[test]
fn meta_tier4_is_monotonic_in_each_signal() {
    let base = Tier4Metrics {
        terminology_consistent: true,
        progress_visible: true,
        default_safe: true,
        narrow_options_survive: true,
    };
    let base_s = tier4_score(&base);
    // Losing any content/robustness property -> never higher.
    assert!(
        tier4_score(&Tier4Metrics {
            terminology_consistent: false,
            ..base
        }) <= base_s,
        "terminology"
    );
    assert!(
        tier4_score(&Tier4Metrics {
            progress_visible: false,
            ..base
        }) <= base_s,
        "progress"
    );
    assert!(
        tier4_score(&Tier4Metrics {
            default_safe: false,
            ..base
        }) <= base_s,
        "default"
    );
    assert!(
        tier4_score(&Tier4Metrics {
            narrow_options_survive: false,
            ..base
        }) <= base_s,
        "narrow"
    );
    // All-good is the unique maximum.
    assert_eq!(base_s, 100.0, "all-good Tier 4 is perfect");
}

#[test]
fn meta_tier5_is_monotonic_in_each_signal() {
    let base = Tier5Metrics {
        excess_keystrokes: 0.0,
        first_input_latency: 0,
        irreducible_decisions: 1,
        dead_end_screens: 0,
        acyclic: true,
    };
    let base_s = tier5_score(&base);
    // Each worse value -> never higher.
    assert!(
        tier5_score(&Tier5Metrics {
            excess_keystrokes: 2.0,
            ..base
        }) <= base_s,
        "excess"
    );
    assert!(
        tier5_score(&Tier5Metrics {
            first_input_latency: 2,
            ..base
        }) <= base_s,
        "latency"
    );
    assert!(
        tier5_score(&Tier5Metrics {
            irreducible_decisions: 3,
            ..base
        }) <= base_s,
        "irreducible"
    );
    assert!(
        tier5_score(&Tier5Metrics {
            dead_end_screens: 1,
            ..base
        }) <= base_s,
        "dead_end"
    );
    assert!(
        tier5_score(&Tier5Metrics {
            acyclic: false,
            ..base
        }) <= base_s,
        "cycle"
    );
}

#[test]
fn meta_tier6_is_monotonic_in_each_signal() {
    let base = ScreenLoad {
        label: "synthetic",
        grade_level: 12.0,
        options: 2,
        jargon_per_100w: 0.0,
        new_concepts: 3,
        questions: 1,
        negations: 0,
    };
    let base_s = tier6_screen_score(&base);
    assert!(
        tier6_screen_score(&ScreenLoad {
            grade_level: 16.0,
            ..base
        }) <= base_s,
        "grade"
    );
    assert!(
        tier6_screen_score(&ScreenLoad { options: 5, ..base }) <= base_s,
        "options"
    );
    assert!(
        tier6_screen_score(&ScreenLoad {
            jargon_per_100w: 20.0,
            ..base
        }) <= base_s,
        "jargon"
    );
    assert!(
        tier6_screen_score(&ScreenLoad {
            new_concepts: 8,
            ..base
        }) <= base_s,
        "concepts"
    );
    assert!(
        tier6_screen_score(&ScreenLoad {
            questions: 4,
            ..base
        }) <= base_s,
        "questions"
    );
    assert!(
        tier6_screen_score(&ScreenLoad {
            negations: 3,
            ..base
        }) <= base_s,
        "negations"
    );
}

#[test]
fn meta_tier7_is_monotonic_in_each_signal() {
    let base = ScreenClarity {
        label: "synthetic",
        primary_actions: 1,
        verbs_lead_instructions: true,
        next_step_visible: true,
        expectation_set: true,
        is_multistep: true,
    };
    let base_s = tier7_screen_score(&base);
    assert!(
        tier7_screen_score(&ScreenClarity {
            primary_actions: 4,
            ..base
        }) <= base_s,
        "actions"
    );
    assert!(
        tier7_screen_score(&ScreenClarity {
            verbs_lead_instructions: false,
            ..base
        }) <= base_s,
        "verbs"
    );
    assert!(
        tier7_screen_score(&ScreenClarity {
            next_step_visible: false,
            ..base
        }) <= base_s,
        "next"
    );
    assert!(
        tier7_screen_score(&ScreenClarity {
            expectation_set: false,
            ..base
        }) <= base_s,
        "expect"
    );
}

#[test]
fn meta_tier8_is_monotonic_in_each_signal() {
    let base = Tier8Metrics {
        back_navigation_ok: true,
        error_recovery_depth: 1,
        no_repeated_prompt: true,
        no_unconfirmed_destructive: true,
        timeout_safe: true,
    };
    let base_s = tier8_score(&base);
    assert!(
        tier8_score(&Tier8Metrics {
            back_navigation_ok: false,
            ..base
        }) <= base_s,
        "back-nav"
    );
    assert!(
        tier8_score(&Tier8Metrics {
            error_recovery_depth: 5,
            ..base
        }) <= base_s,
        "recovery-depth"
    );
    assert!(
        tier8_score(&Tier8Metrics {
            no_repeated_prompt: false,
            ..base
        }) <= base_s,
        "repeated"
    );
    assert!(
        tier8_score(&Tier8Metrics {
            no_unconfirmed_destructive: false,
            ..base
        }) <= base_s,
        "destructive"
    );
    assert!(
        tier8_score(&Tier8Metrics {
            timeout_safe: false,
            ..base
        }) <= base_s,
        "timeout"
    );
}

#[test]
fn meta_tier9_is_monotonic_in_each_signal() {
    let base = Tier9Metrics {
        countdown_slack_secs: 10.0,
        no_forced_wait: true,
        max_blocker_secs: 60,
    };
    let base_s = tier9_score(&base);
    assert!(
        tier9_score(&Tier9Metrics {
            countdown_slack_secs: -10.0,
            ..base
        }) <= base_s,
        "countdown"
    );
    assert!(
        tier9_score(&Tier9Metrics {
            no_forced_wait: false,
            ..base
        }) <= base_s,
        "forced-wait"
    );
    assert!(
        tier9_score(&Tier9Metrics {
            max_blocker_secs: 300,
            ..base
        }) <= base_s,
        "blocker"
    );
}

#[test]
fn meta_tier10_is_monotonic_in_each_signal() {
    let base = Tier10Metrics {
        max_nonascii_prose_chars: 0,
        color_independent_selection: true,
        logical_reading_order: true,
    };
    let base_s = tier10_score(&base);
    assert!(
        tier10_score(&Tier10Metrics {
            max_nonascii_prose_chars: 5,
            ..base
        }) <= base_s,
        "unicode"
    );
    assert!(
        tier10_score(&Tier10Metrics {
            color_independent_selection: false,
            ..base
        }) <= base_s,
        "color"
    );
    assert!(
        tier10_score(&Tier10Metrics {
            logical_reading_order: false,
            ..base
        }) <= base_s,
        "order"
    );
}
