// Purpose: Run a D0, D1 and D7 return journey across fresh Agents rebuilt from disk, including a provider outage, and score retention readiness.
// Invariants: Each day starts from the persisted session, keeps title, working dir and memory markers, and the retry after the outage uses both earlier sessions.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/retention_readiness/journey.rs
// ├── crates/jcode-app-core/src/agent_tests/retention_readiness.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn retention_readiness_scorecard() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("retention readiness home");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let _home_restore = RetentionHomeRestore(previous_home);

    let provider_fixture = RetentionReadinessProvider::new();
    let provider: std::sync::Arc<dyn Provider> = std::sync::Arc::new(provider_fixture.clone());
    let registry = Registry::new(provider.clone()).await;

    // D0: one prompt reaches a deterministic useful answer and creates durable
    // state that a return journey can benefit from.
    let mut d0 = Agent::new(provider.clone(), registry.clone());
    d0.session
        .rename_title(Some("Retention cohort project".to_string()));
    d0.session.working_dir = Some("/synthetic/retention-project".to_string());
    d0.session.record_memory_injection(
        "cohort preference".to_string(),
        "Prefer deterministic validation".to_string(),
        1,
        0,
        vec!["retention-memory-v1".to_string()],
    );
    let session_id = d0.session_id().to_string();
    let d0_answer = d0
        .run_once_capture("D0_ACTIVATE explain this project")
        .await
        .expect("D0 activation turn");
    d0.session.save().expect("persist D0 state");
    drop(d0);

    let persisted_d0 = Session::load(&session_id).expect("load D0 session");

    // D1: construct a new Agent from disk, not the old in-memory object. The
    // fixture only returns CONTINUITY_D1 when the real provider transcript still
    // contains both D0's prompt and its useful answer.
    let d1_provider: std::sync::Arc<dyn Provider> = std::sync::Arc::new(provider_fixture.clone());
    let d1_registry = Registry::new(d1_provider.clone()).await;
    let mut d1 = Agent::new_with_session(d1_provider, d1_registry, persisted_d0, None);
    let d1_answer = d1
        .run_once_capture("D1_RETURN continue without restating context")
        .await
        .expect("D1 return turn");
    d1.session.save().expect("persist D1 state");
    drop(d1);

    // D7: inject one deterministic provider outage. The failed user turn must be
    // durable, the process-like rehydrate must work, and one retry must produce
    // value that depends on BOTH earlier sessions.
    let persisted_d1 = Session::load(&session_id).expect("load D1 session");
    let d1_message_count = persisted_d1.messages.len();
    let title_preserved = persisted_d1.custom_title.as_deref() == Some("Retention cohort project");
    let working_dir_preserved =
        persisted_d1.working_dir.as_deref() == Some("/synthetic/retention-project");
    let memory_marker_preserved = persisted_d1
        .injected_memory_ids()
        .iter()
        .any(|id| id == "retention-memory-v1");
    let d7_provider: std::sync::Arc<dyn Provider> = std::sync::Arc::new(provider_fixture.clone());
    let d7_registry = Registry::new(d7_provider.clone()).await;
    let mut d7 = Agent::new_with_session(d7_provider, d7_registry, persisted_d1, None);
    let outage = d7
        .run_once_capture("D7_RECOVER finish the longitudinal task")
        .await;
    drop(d7);

    let after_failure = Session::load(&session_id).expect("session survives outage");
    let history_preserved_after_failure = after_failure.messages.len() > d1_message_count
        && after_failure.messages.iter().any(|stored| {
            message_text(&stored.to_message()).contains("D7_RECOVER finish the longitudinal task")
        });
    let recovered_provider: std::sync::Arc<dyn Provider> =
        std::sync::Arc::new(provider_fixture.clone());
    let recovered_registry = Registry::new(recovered_provider.clone()).await;
    let mut recovered =
        Agent::new_with_session(recovered_provider, recovered_registry, after_failure, None);
    let d7_answer = recovered
        .run_once_capture("D7_RECOVER retry once")
        .await
        .expect("D7 recovery turn");
    recovered
        .session
        .save()
        .expect("persist recovered D7 state");

    let snapshots = provider_fixture.transcript_snapshots();
    let d1_context_available = snapshots.iter().any(|snapshot| {
        snapshot.iter().any(|text| text.contains("D1_RETURN"))
            && snapshot.iter().any(|text| text.contains("D0_ACTIVATE"))
            && snapshot.iter().any(|text| text.contains("VALUE_D0"))
    });

    let evidence = RetentionJourneyEvidence {
        first_value: d0_answer.contains("VALUE_D0"),
        session_persisted: Session::load(&session_id).is_ok(),
        d1_context_available: d1_context_available && d1_answer.contains("CONTINUITY_D1"),
        restatement_steps: 0,
        return_prompts_to_value: 1,
        title_preserved,
        working_dir_preserved,
        memory_marker_preserved,
        history_preserved_after_failure,
        outage_surfaced: outage.is_err(),
        recovery_retries: 1,
        recovered_value: d7_answer.contains("COMPOUNDED_D7"),
        compounded_value: d7_answer.contains("COMPOUNDED_D7"),
    };
    let scores = retention_dimension_scores(&evidence);
    let behavioral = scores.behavioral_score();

    // Coverage is reported separately and gates the headline. V1 scores six
    // deterministic factors but deliberately defers tool-backed first value and
    // credential/provider/OS return parity. A perfect covered journey therefore
    // cannot be misreported as perfect evidence about retention overall.
    let factors = retention_factor_registry();
    let scored_factors = factors
        .iter()
        .filter(|factor| factor.status == RetentionFactorStatus::Scored)
        .count();
    let acknowledged_factors = factors
        .iter()
        .filter(|factor| factor.status != RetentionFactorStatus::ObservedOnly)
        .count();
    let evidence_coverage = scored_factors as f64 / acknowledged_factors as f64 * 100.0;
    let coverage_adjusted = behavioral * evidence_coverage / 100.0;

    println!("\n================ RETENTION READINESS (SYNTHETIC COHORT) ================");
    println!("This is a deterministic product-readiness proxy, NOT observed user retention.\n");
    println!("journey   boundary   outcome");
    println!(
        "D0        activate   {}",
        if evidence.first_value {
            "useful value"
        } else {
            "FAIL"
        }
    );
    println!(
        "D1        return     {}",
        if evidence.d1_context_available {
            "context continued"
        } else {
            "FAIL"
        }
    );
    println!(
        "D7        outage     {}",
        if evidence.outage_surfaced {
            "surfaced"
        } else {
            "FAIL"
        }
    );
    println!(
        "D7        retry      {}",
        if evidence.recovered_value {
            "recovered + compounded"
        } else {
            "FAIL"
        }
    );
    println!("\n-- dimensions (weighted geometric mean) --");
    for (name, score, weight) in scores.values() {
        println!(
            "{name:<26} {score:>5.1} / 100  weight={weight:.0}%",
            weight = weight * 100.0
        );
    }
    println!("\nBEHAVIORAL READINESS  : {behavioral:>5.1} / 100");
    println!(
        "EVIDENCE COVERAGE     : {evidence_coverage:>5.1} / 100 ({scored_factors}/{acknowledged_factors} factors)"
    );
    println!("COVERAGE-ADJUSTED     : {coverage_adjusted:>5.1} / 100");
    for factor in factors
        .iter()
        .filter(|factor| factor.status == RetentionFactorStatus::Deferred)
    {
        println!(
            "Deferred              : {} ({})",
            factor.name, factor.rationale
        );
    }
    println!("Observed counterpart  : D1/D7/D30 meaningful-work cohorts (telemetry, separate)\n");

    // Hard gates: no weighted average may hide loss of first value, continuity,
    // durable state, recovery, or compounded context.
    assert!(evidence.first_value, "D0 did not reach useful first value");
    assert!(
        evidence.session_persisted,
        "synthetic cohort session was not durable"
    );
    assert!(
        evidence.d1_context_available,
        "D1 return lost prior context"
    );
    assert!(
        evidence.title_preserved
            && evidence.working_dir_preserved
            && evidence.memory_marker_preserved,
        "D1 return lost persisted metadata or memory state"
    );
    assert!(
        evidence.history_preserved_after_failure,
        "provider outage lost session history"
    );
    assert!(
        evidence.outage_surfaced && evidence.recovered_value,
        "provider outage did not recover in one retry"
    );
    assert!(
        evidence.compounded_value,
        "D7 result did not depend on D0 + D1 context"
    );
    assert!(
        behavioral >= 80.0,
        "behavioral retention readiness regressed: {behavioral:.1}"
    );
}
