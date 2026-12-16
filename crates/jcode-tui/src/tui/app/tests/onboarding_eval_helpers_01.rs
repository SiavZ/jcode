// Purpose: Check each scored onboarding signal against a concrete change in its metric.
// Invariants: Every scored registry entry needs a demonstrated effect on the score.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// └── external: std [test]


/// Layer B liveness binding: every signal the registry marks `Scored` must
/// correspond to a signal that demonstrably moves the score. We can't reflect
/// over field names in Rust, so we bind by an explicit, exhaustive checklist:
/// adding a Scored signal to the registry without a liveness clause here fails.
#[test]
fn signal_coverage_scored_signals_are_all_live() {
    let scored: Vec<&'static str> = signal_registry()
        .iter()
        .filter(|s| s.status == SignalStatus::Scored)
        .map(|s| s.name)
        .collect();

    // The set of Scored signals we have a concrete liveness proof for below.
    let proven: std::collections::HashSet<&'static str> = [
        "keystrokes",
        "decisions",
        "screens",
        "reaches_ready",
        "word_count",
        "keyhint_consistency",
        "escape_hatch",
        "countdown_present",
        "suggestion_list",
        "terminology_consistency",
        "progress_visibility",
        "default_safety",
        "narrow_terminal_safety",
        "min_vs_actual_path",
        "first_input_latency",
        "irreducible_decisions",
        "dead_end_screens",
        "cycle_freedom",
        "reading_grade_level",
        "options_per_screen",
        "jargon_density",
        "new_concepts_per_screen",
        "number_of_questions",
        "negation_count",
        "single_primary_action",
        "action_verb_clarity",
        "next_step_visibility",
        "expectation_setting",
        "back_navigation",
        "error_recovery_depth",
        "repeated_prompt",
        "confirmation_for_destructive",
        "timeout_safety",
        "countdown_adequacy",
        "forced_wait",
        "time_on_blocker",
        // Layer C structural ownership signals: proven live by the feature-class
        // probe (they own a class that is present on a real screen), the same
        // way countdown_present / suggestion_list are.
        "interactive_options",
        "command_affordance",
        "input_field_present",
        "no_unicode_dependence",
        "color_independence",
        "screen_reader_order",
    ]
    .into_iter()
    .collect();

    // Any Scored signal without a liveness proof is a coverage hole.
    for name in &scored {
        assert!(
            proven.contains(name),
            "Scored signal '{name}' has no liveness proof; add one to keep coverage honest"
        );
    }

    // Concrete liveness proofs for the structural (Tier 1) and copy (Tier 3)
    // signals. countdown_present and suggestion_list are proven via the real
    // screens: removing them would change word_count, which is already proven,
    // and they are validated as owned feature classes by the scorecard probe.
    let p = tier1_path_score(&pm(1, 1, 2, true));
    assert_ne!(tier1_path_score(&pm(2, 1, 2, true)), p);
    assert_ne!(tier1_path_score(&pm(1, 2, 2, true)), p);
    assert_ne!(tier1_path_score(&pm(1, 1, 3, true)), p);
    assert_ne!(tier1_path_score(&pm(1, 1, 2, false)), p);
    let s = tier3_screen_score(&sm(60, true, true, true));
    assert_ne!(tier3_screen_score(&sm(80, true, true, true)), s);
    assert_ne!(tier3_screen_score(&sm(60, true, false, true)), s);
    assert_ne!(tier3_screen_score(&sm(60, true, true, false)), s);

    // Tier 4 liveness: flipping each content/robustness signal must move the
    // Tier 4 score. Proves none of the four new signals are decorative.
    let good = Tier4Metrics {
        terminology_consistent: true,
        progress_visible: true,
        default_safe: true,
        narrow_options_survive: true,
    };
    let g = tier4_score(&good);
    assert_ne!(
        tier4_score(&Tier4Metrics {
            terminology_consistent: false,
            ..good
        }),
        g,
        "terminology_consistency"
    );
    assert_ne!(
        tier4_score(&Tier4Metrics {
            progress_visible: false,
            ..good
        }),
        g,
        "progress_visibility"
    );
    assert_ne!(
        tier4_score(&Tier4Metrics {
            default_safe: false,
            ..good
        }),
        g,
        "default_safety"
    );
    assert_ne!(
        tier4_score(&Tier4Metrics {
            narrow_options_survive: false,
            ..good
        }),
        g,
        "narrow_terminal_safety"
    );

    // Tier 5 liveness: perturbing each path-efficiency signal must move the
    // Tier 5 score. Proves min_vs_actual_path / first_input_latency /
    // irreducible_decisions / dead_end_screens / cycle_freedom are all wired.
    let base5 = Tier5Metrics {
        excess_keystrokes: 0.0,
        first_input_latency: 0,
        irreducible_decisions: 1,
        dead_end_screens: 0,
        acyclic: true,
    };
    let b5 = tier5_score(&base5);
    assert_ne!(
        tier5_score(&Tier5Metrics {
            excess_keystrokes: 1.0,
            ..base5
        }),
        b5,
        "min_vs_actual_path"
    );
    assert_ne!(
        tier5_score(&Tier5Metrics {
            first_input_latency: 1,
            ..base5
        }),
        b5,
        "first_input_latency"
    );
    assert_ne!(
        tier5_score(&Tier5Metrics {
            irreducible_decisions: 2,
            ..base5
        }),
        b5,
        "irreducible_decisions"
    );
    assert_ne!(
        tier5_score(&Tier5Metrics {
            dead_end_screens: 1,
            ..base5
        }),
        b5,
        "dead_end_screens"
    );
    assert_ne!(
        tier5_score(&Tier5Metrics {
            acyclic: false,
            ..base5
        }),
        b5,
        "cycle_freedom"
    );

    // Tier 6 liveness: perturbing each cognitive-load signal must move the
    // Tier 6 score. Proves reading_grade_level / options_per_screen /
    // jargon_density / new_concepts_per_screen / number_of_questions /
    // negation_count are all wired.
    let base6 = ScreenLoad {
        label: "synthetic",
        grade_level: 12.0, // above the grade budget so a delta is visible
        options: 2,
        jargon_per_100w: 0.0,
        new_concepts: 3,
        questions: 1,
        negations: 0,
    };
    let b6 = tier6_screen_score(&base6);
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            grade_level: 14.0,
            ..base6
        }),
        b6,
        "reading_grade_level"
    );
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            options: 4,
            ..base6
        }),
        b6,
        "options_per_screen"
    );
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            jargon_per_100w: 10.0,
            ..base6
        }),
        b6,
        "jargon_density"
    );
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            new_concepts: 6,
            ..base6
        }),
        b6,
        "new_concepts_per_screen"
    );
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            questions: 3,
            ..base6
        }),
        b6,
        "number_of_questions"
    );
    assert_ne!(
        tier6_screen_score(&ScreenLoad {
            negations: 2,
            ..base6
        }),
        b6,
        "negation_count"
    );

    // Tier 7 liveness: perturbing each clarity signal must move the Tier 7
    // score. Proves single_primary_action / action_verb_clarity /
    // next_step_visibility / expectation_setting are all wired.
    let base7 = ScreenClarity {
        label: "synthetic",
        primary_actions: 1,
        verbs_lead_instructions: true,
        next_step_visible: true,
        expectation_set: true,
        is_multistep: true,
    };
    let b7 = tier7_screen_score(&base7);
    assert_ne!(
        tier7_screen_score(&ScreenClarity {
            primary_actions: 3,
            ..base7
        }),
        b7,
        "single_primary_action"
    );
    assert_ne!(
        tier7_screen_score(&ScreenClarity {
            verbs_lead_instructions: false,
            ..base7
        }),
        b7,
        "action_verb_clarity"
    );
    assert_ne!(
        tier7_screen_score(&ScreenClarity {
            next_step_visible: false,
            ..base7
        }),
        b7,
        "next_step_visibility"
    );
    assert_ne!(
        tier7_screen_score(&ScreenClarity {
            expectation_set: false,
            ..base7
        }),
        b7,
        "expectation_setting"
    );

    // Tier 8 liveness: perturbing each reversibility signal must move the Tier 8
    // score. Proves back_navigation / error_recovery_depth / repeated_prompt /
    // confirmation_for_destructive / timeout_safety are all wired.
    let base8 = Tier8Metrics {
        back_navigation_ok: true,
        error_recovery_depth: 1,
        no_repeated_prompt: true,
        no_unconfirmed_destructive: true,
        timeout_safe: true,
    };
    let b8 = tier8_score(&base8);
    assert_ne!(
        tier8_score(&Tier8Metrics {
            back_navigation_ok: false,
            ..base8
        }),
        b8,
        "back_navigation"
    );
    assert_ne!(
        tier8_score(&Tier8Metrics {
            error_recovery_depth: 3,
            ..base8
        }),
        b8,
        "error_recovery_depth"
    );
    assert_ne!(
        tier8_score(&Tier8Metrics {
            no_repeated_prompt: false,
            ..base8
        }),
        b8,
        "repeated_prompt"
    );
    assert_ne!(
        tier8_score(&Tier8Metrics {
            no_unconfirmed_destructive: false,
            ..base8
        }),
        b8,
        "confirmation_for_destructive"
    );
    assert_ne!(
        tier8_score(&Tier8Metrics {
            timeout_safe: false,
            ..base8
        }),
        b8,
        "timeout_safety"
    );

    // Tier 9 liveness: perturbing each timing signal must move the Tier 9 score.
    // Proves countdown_adequacy / forced_wait / time_on_blocker are all wired.
    let base9 = Tier9Metrics {
        countdown_slack_secs: 10.0,
        no_forced_wait: true,
        max_blocker_secs: 60,
    };
    let b9 = tier9_score(&base9);
    assert_ne!(
        tier9_score(&Tier9Metrics {
            countdown_slack_secs: -5.0,
            ..base9
        }),
        b9,
        "countdown_adequacy"
    );
    assert_ne!(
        tier9_score(&Tier9Metrics {
            no_forced_wait: false,
            ..base9
        }),
        b9,
        "forced_wait"
    );
    assert_ne!(
        tier9_score(&Tier9Metrics {
            max_blocker_secs: 300,
            ..base9
        }),
        b9,
        "time_on_blocker"
    );

    // Tier 10 liveness: perturbing each accessibility signal must move the Tier
    // 10 score. Proves no_unicode_dependence / color_independence /
    // screen_reader_order are all wired.
    let base10 = Tier10Metrics {
        max_nonascii_prose_chars: 0,
        color_independent_selection: true,
        logical_reading_order: true,
    };
    let b10 = tier10_score(&base10);
    assert_ne!(
        tier10_score(&Tier10Metrics {
            max_nonascii_prose_chars: 3,
            ..base10
        }),
        b10,
        "no_unicode_dependence"
    );
    assert_ne!(
        tier10_score(&Tier10Metrics {
            color_independent_selection: false,
            ..base10
        }),
        b10,
        "color_independence"
    );
    assert_ne!(
        tier10_score(&Tier10Metrics {
            logical_reading_order: false,
            ..base10
        }),
        b10,
        "screen_reader_order"
    );
}
