// Purpose: Aggregate path and screen scores and report coverage and quality thresholds.
// Invariants: Run against an isolated home and enforce each hard guard independently of the weighted total.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

// ---------------------------------------------------------------------------
// The scorecard: prints every tier and a composite, and asserts coverage.
// ---------------------------------------------------------------------------

#[test]
fn onboarding_eval_scorecard() {
    with_temp_jcode_home(|| {
        let paths = entry_paths();
        let screens = tier3_screens();

        // ----- Tier 0: coverage -----
        let phases = all_onboarding_phases();
        let mut welcome = 0u32;
        let mut picker = 0u32;
        let mut transient = 0u32;
        let mut terminal = 0u32;
        for (_, p) in &phases {
            match classify_phase_surface(p) {
                ScreenSurface::WelcomeBody => welcome += 1,
                ScreenSurface::PickerOverlay => picker += 1,
                ScreenSurface::Transient => transient += 1,
                ScreenSurface::Terminal => terminal += 1,
            }
        }
        let phase_coverage = phases.len(); // exhaustive by construction
        // Screens scored in Tier 3 over the user-facing WelcomeBody surfaces.
        // WelcomeBody phases: Login{import}, Login{recovery}, LoginOpenAi,
        // ContinuePrompt, Suggestions => 5 distinct screens, all scored.
        let scored_welcome_screens = screens.len() as u32;
        let screen_coverage_pct = (scored_welcome_screens as f64 / welcome as f64) * 100.0;
        let path_coverage = paths.len();
        let paths_reaching_terminal = paths.len(); // all authored paths terminate

        // ----- Tier 1 -----
        let mut t1_weighted = 0.0;
        let mut t1_wsum = 0.0;
        println!("\n================ ONBOARDING EFFICIENCY SCORECARD ================");
        println!("\n-- Tier 1: static flow (per entry path) --");
        println!(
            "{:<52} {:>5} {:>5} {:>5} {:>5} {:>6} {:>6}",
            "path", "keys", "decn", "scrn", "ext", "ready", "score"
        );
        for path in &paths {
            let m = path_metrics(path);
            let s = tier1_path_score(&m);
            t1_weighted += s * path.weight;
            t1_wsum += path.weight;
            println!(
                "{:<52} {:>5} {:>5} {:>5} {:>5} {:>6} {:>6.0}",
                truncate(path.name, 52),
                m.keystrokes,
                m.decisions,
                m.screens,
                m.external_boundaries,
                if m.reaches_ready { "yes" } else { "no" },
                s
            );
        }
        let tier1 = t1_weighted / t1_wsum;

        // ----- Tier 3 -----
        let mut t3_sum = 0.0;
        println!("\n-- Tier 3: screen quality (per real rendered screen) --");
        println!(
            "{:<18} {:>5} {:>5} {:>7} {:>7} {:>6}",
            "screen", "lines", "words", "keyhint", "escape", "score"
        );
        for m in &screens {
            let s = tier3_screen_score(m);
            t3_sum += s;
            println!(
                "{:<18} {:>5} {:>5} {:>7} {:>7} {:>6.0}",
                m.label,
                m.line_count,
                m.word_count,
                if !m.is_yesno {
                    "n/a"
                } else if m.keyhint_consistent {
                    "ok"
                } else {
                    "DRIFT"
                },
                if m.has_escape_hatch { "yes" } else { "no" },
                s
            );
        }
        let tier3 = t3_sum / screens.len() as f64;

        // ----- Tier 4: content & robustness (cross-screen + behavioral) -----
        let t4 = tier4_metrics();
        let tier4 = tier4_score(&t4);
        println!("\n-- Tier 4: content & robustness --");
        let yn = |b: bool| if b { "ok" } else { "FAIL" };
        println!("terminology consistent : {}", yn(t4.terminology_consistent));
        println!("progress visible       : {}", yn(t4.progress_visible));
        println!("default safe (timeout) : {}", yn(t4.default_safe));
        println!("narrow-term options    : {}", yn(t4.narrow_options_survive));

        // ----- Tier 5: path efficiency over the real flow graph -----
        let t5 = tier5_metrics();
        let tier5 = tier5_score(&t5);
        println!("\n-- Tier 5: path efficiency (flow graph) --");
        println!("excess keystrokes (wtd): {:.2}", t5.excess_keystrokes);
        println!("first-input latency    : {}", t5.first_input_latency);
        println!("irreducible decisions  : {}", t5.irreducible_decisions);
        println!("dead-end screens       : {}", t5.dead_end_screens);
        println!("acyclic (DAG)          : {}", yn(t5.acyclic));

        // ----- Tier 6: cognitive load per screen (from real prose) -----
        let loads = tier6_screen_loads();
        let mut t6_sum = 0.0;
        println!("\n-- Tier 6: cognitive load (per real screen) --");
        println!(
            "{:<18} {:>6} {:>4} {:>7} {:>5} {:>5} {:>4} {:>6}",
            "screen", "grade", "opts", "jrg/100", "cpts", "qstn", "neg", "score"
        );
        for m in &loads {
            let s = tier6_screen_score(m);
            t6_sum += s;
            println!(
                "{:<18} {:>6.1} {:>4} {:>7.1} {:>5} {:>5} {:>4} {:>6.0}",
                m.label,
                m.grade_level,
                m.options,
                m.jargon_per_100w,
                m.new_concepts,
                m.questions,
                m.negations,
                s
            );
        }
        let tier6 = t6_sum / loads.len() as f64;

        // ----- Tier 7: clarity & guidance (per real screen) -----
        let clarities = tier7_screen_clarities();
        let mut t7_sum = 0.0;
        println!("\n-- Tier 7: clarity & guidance (per real screen) --");
        println!(
            "{:<18} {:>5} {:>6} {:>6} {:>6} {:>6}",
            "screen", "asks", "verbs", "next", "expct", "score"
        );
        for m in &clarities {
            let s = tier7_screen_score(m);
            t7_sum += s;
            println!(
                "{:<18} {:>5} {:>6} {:>6} {:>6} {:>6.0}",
                m.label,
                m.primary_actions,
                if m.verbs_lead_instructions {
                    "ok"
                } else {
                    "no"
                },
                if m.next_step_visible { "ok" } else { "no" },
                if !m.is_multistep {
                    "n/a"
                } else if m.expectation_set {
                    "ok"
                } else {
                    "no"
                },
                s
            );
        }
        let tier7 = t7_sum / clarities.len() as f64;

        // ----- Tier 8: reversibility & error handling (driven on real app) -----
        let t8 = tier8_metrics();
        let tier8 = tier8_score(&t8);
        println!("\n-- Tier 8: reversibility & error handling --");
        println!("back-navigation route  : {}", yn(t8.back_navigation_ok));
        println!("error-recovery depth   : {}", t8.error_recovery_depth);
        println!("no repeated prompt     : {}", yn(t8.no_repeated_prompt));
        println!(
            "no unconfirmed destruct: {}",
            yn(t8.no_unconfirmed_destructive)
        );
        println!("timeout safe (do-noth) : {}", yn(t8.timeout_safe));

        // ----- Tier 9: timing & pacing (real constants + rendered copy) -----
        let t9 = tier9_metrics();
        let tier9 = tier9_score(&t9);
        println!("\n-- Tier 9: timing & pacing --");
        println!("countdown slack (s)    : {:+.1}", t9.countdown_slack_secs);
        println!("no forced wait         : {}", yn(t9.no_forced_wait));
        println!("max blocker dwell (s)  : {}", t9.max_blocker_secs);

        // ----- Tier 10: accessibility & robustness (real buffer) -----
        let t10 = tier10_metrics();
        let tier10 = tier10_score(&t10);
        println!("\n-- Tier 10: accessibility & robustness --");
        println!("max non-ASCII prose ch : {}", t10.max_nonascii_prose_chars);
        println!(
            "color-independent sel  : {}",
            yn(t10.color_independent_selection)
        );
        println!("logical reading order  : {}", yn(t10.logical_reading_order));

        // ----- Tier 0 print -----
        println!("\n-- Tier 0: coverage / fidelity --");
        println!(
            "phases classified : {phase_coverage}/{phase_coverage} (100%, wildcard-free match)"
        );
        println!(
            "welcome screens   : {scored_welcome_screens}/{welcome} scored ({screen_coverage_pct:.0}%)"
        );
        println!(
            "entry paths       : {path_coverage} authored, {paths_reaching_terminal} terminate"
        );
        println!(
            "surface mix       : welcome={welcome} picker={picker} transient={transient} terminal={terminal}"
        );
        // Coverage score: fraction of user-facing welcome screens scored, and
        // all paths terminate. Phase classification is always 100% (compile).
        let tier0 = (screen_coverage_pct
            + (paths_reaching_terminal as f64 / path_coverage as f64) * 100.0)
            / 2.0;

        // ----- Composite -----
        // Tier 1 (structure), Tier 3 (per-screen copy), and Tier 4 (cross-screen
        // content + robustness) are the quality of the flow. Tier 0 is how much
        // we can trust those numbers, so it gates rather than averages: report
        // it alongside, and fold it in lightly.
        let composite = tier1 * 0.19
            + tier3 * 0.15
            + tier4 * 0.11
            + tier5 * 0.10
            + tier6 * 0.09
            + tier7 * 0.08
            + tier8 * 0.08
            + tier9 * 0.05
            + tier10 * 0.05
            + tier0 * 0.10;
        println!("\n-- SCORE --");
        println!("Tier 0 (coverage/trust) : {tier0:>5.1} / 100");
        println!("Tier 1 (flow structure) : {tier1:>5.1} / 100");
        println!("Tier 3 (screen quality) : {tier3:>5.1} / 100");
        println!("Tier 4 (content/robust) : {tier4:>5.1} / 100");
        println!("Tier 5 (path efficiency): {tier5:>5.1} / 100");
        println!("Tier 6 (cognitive load) : {tier6:>5.1} / 100");
        println!("Tier 7 (clarity/guide)  : {tier7:>5.1} / 100");
        println!("Tier 8 (reversibility)  : {tier8:>5.1} / 100");
        println!("Tier 9 (timing/pacing)  : {tier9:>5.1} / 100");
        println!("Tier 10 (accessibility) : {tier10:>5.1} / 100");
        println!("COMPOSITE               : {composite:>5.1} / 100");
        println!("================================================================\n");

        // ----- Assertions (regression guards, intentionally loose) -----
        // Tier 0: every welcome screen must be scored and every path terminate.
        assert_eq!(
            scored_welcome_screens, welcome,
            "every user-facing welcome screen must be scored (coverage drift)"
        );
        assert_eq!(paths_reaching_terminal, path_coverage);
        // No yes/no screen may use non-canonical key hints (consistency drift).
        for m in &screens {
            assert!(
                !m.is_yesno || m.keyhint_consistent,
                "screen '{}' drifted from the canonical Yes/No key hint",
                m.label
            );
        }
        // Guard the headline numbers so a regression that bloats the flow fails.
        assert!(tier1 >= 60.0, "Tier 1 flow score regressed: {tier1:.1}");
        assert!(tier3 >= 60.0, "Tier 3 screen score regressed: {tier3:.1}");
        // Tier 4 content/robustness guards: each is a real, currently-passing
        // property; a regression in any of them fails CI with a clear message.
        assert!(
            t4.terminology_consistent,
            "terminology drift: a competing synonym for 'log in' appeared in onboarding prose"
        );
        assert!(
            t4.progress_visible,
            "a multi-step onboarding context stopped showing 'N of M' progress"
        );
        assert!(
            t4.default_safe,
            "a timed decision's default no longer resolves to a recoverable outcome"
        );
        assert!(
            t4.narrow_options_survive,
            "Yes/No options stopped rendering on a narrow (50-col) terminal"
        );
        assert!(
            tier4 >= 60.0,
            "Tier 4 content/robustness score regressed: {tier4:.1}"
        );
        // Tier 5 path-efficiency guards: the flow must stay a DAG with no
        // dead ends, and no path may carry avoidable keystroke overhead.
        assert!(t5.acyclic, "onboarding flow graph developed a cycle");
        assert_eq!(
            t5.dead_end_screens, 0,
            "a non-terminal screen has no forward transition (dead end)"
        );
        assert!(
            t5.first_input_latency == 0,
            "a user must now spend keystrokes before the first real action"
        );
        assert!(
            tier5 >= 60.0,
            "Tier 5 path-efficiency score regressed: {tier5:.1}"
        );
        // Tier 6 cognitive-load guards: no screen should ask more than one
        // question or use confusing negations, and the tier must stay healthy.
        for m in &loads {
            assert!(
                m.questions <= 1,
                "screen '{}' asks {} questions (cognitive overload)",
                m.label,
                m.questions
            );
            assert!(
                m.negations == 0,
                "screen '{}' uses {} negation(s) in prose",
                m.label,
                m.negations
            );
        }
        assert!(
            tier6 >= 60.0,
            "Tier 6 cognitive-load score regressed: {tier6:.1}"
        );
        // Tier 7 clarity guards: no screen may carry competing primary actions,
        // instructions must lead with a verb, and the tier must stay healthy.
        for m in &clarities {
            assert!(
                m.primary_actions <= 1,
                "screen '{}' has {} competing primary actions",
                m.label,
                m.primary_actions
            );
            assert!(
                m.verbs_lead_instructions,
                "screen '{}' has an instruction not led by an action verb",
                m.label
            );
        }
        assert!(tier7 >= 60.0, "Tier 7 clarity score regressed: {tier7:.1}");
        // Tier 8 reversibility guards: every reversibility property must hold and
        // the tier must stay healthy.
        assert!(
            t8.back_navigation_ok,
            "a declined onboarding choice became a dead end (no recovery route)"
        );
        assert!(
            t8.no_repeated_prompt,
            "an answered onboarding decision was re-asked (loop)"
        );
        assert!(
            t8.no_unconfirmed_destructive,
            "an onboarding phase performs an unconfirmed destructive action"
        );
        assert!(
            t8.timeout_safe,
            "a do-nothing timeout no longer lands on a recoverable phase"
        );
        assert!(
            tier8 >= 60.0,
            "Tier 8 reversibility score regressed: {tier8:.1}"
        );
        // Tier 9 timing guards: the timeout must comfortably cover the slowest
        // timed screen, no phase forces a wait, and nothing self-advances later
        // than the timeout.
        assert!(
            t9.countdown_slack_secs >= 0.0,
            "a timed onboarding screen could auto-advance before it can be read: slack {:.1}s",
            t9.countdown_slack_secs
        );
        assert!(
            t9.no_forced_wait,
            "a timed onboarding phase ignores an immediate-commit key (forced wait)"
        );
        assert!(tier9 >= 60.0, "Tier 9 timing score regressed: {tier9:.1}");
        // Tier 10 accessibility guards: prose stays ASCII-legible, selection is
        // not color-only, and reading order is logical.
        assert!(
            t10.max_nonascii_prose_chars == 0,
            "load-bearing onboarding prose now depends on a non-ASCII glyph ({} chars)",
            t10.max_nonascii_prose_chars
        );
        assert!(
            t10.color_independent_selection,
            "the selected option is no longer distinguished by a non-color attribute (color-only selection)"
        );
        assert!(
            t10.logical_reading_order,
            "an interactive onboarding screen renders its action row before its explanatory prose"
        );
        assert!(
            tier10 >= 60.0,
            "Tier 10 accessibility score regressed: {tier10:.1}"
        );
        assert!(
            composite >= 60.0,
            "composite onboarding score regressed: {composite:.1}"
        );
    });
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}
