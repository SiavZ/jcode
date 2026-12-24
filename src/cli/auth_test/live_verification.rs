// Purpose: Save the auth test result and its live verification event.
// Invariants: A write failure is logged and never fails the test run.
// Outbound module/file tree:
// src/cli/auth_test/live_verification.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── src/cli/auth_test.rs
// └── src/cli/auth_test/types.rs
use super::*;

pub(super) fn persist_auth_test_report(report: &AuthTestProviderReport, model: Option<&str>) {
    let step_map = report
        .steps
        .iter()
        // A skipped step proves nothing: save it as not run.
        .filter(|step| !auth_test_step_is_skipped(step))
        .map(|step| (step.name.as_str(), step.ok))
        .collect::<HashMap<_, _>>();
    let summary = report
        .steps
        .iter()
        .find(|step| !step.ok)
        .map(|step| format!("{}: {}", step.name, step.detail))
        .or_else(|| {
            report
                .steps
                .last()
                .map(|step| format!("{}: {}", step.name, step.detail))
        })
        .unwrap_or_else(|| "No validation steps recorded.".to_string());

    let record = crate::auth::validation::ProviderValidationRecord {
        checked_at_ms: chrono::Utc::now().timestamp_millis(),
        success: report.success,
        provider_smoke_ok: step_map.get("provider_smoke").copied(),
        tool_smoke_ok: step_map.get("tool_smoke").copied(),
        summary,
    };

    if let Err(err) = crate::auth::validation::save(&report.provider, record) {
        crate::logging::warn(&format!(
            "failed to persist auth validation result for {}: {}",
            report.provider, err
        ));
    }

    if let Err(err) = persist_auth_test_live_verification_event(report, model) {
        crate::logging::warn(&format!(
            "failed to persist auth-test live verification event for {}: {}",
            report.provider, err
        ));
    }
}

fn persist_auth_test_live_verification_event(
    report: &AuthTestProviderReport,
    model: Option<&str>,
) -> Result<()> {
    let mut stages = Vec::new();
    let mut expected = Vec::new();
    let mut capabilities = Vec::new();

    for step in &report.steps {
        match step.name.as_str() {
            "credential_probe" => {
                expected.push(crate::live_tests::checkpoints::AUTH_CREDENTIAL_LOADED);
                stages.push(auth_test_step_stage(
                    crate::live_tests::checkpoints::AUTH_CREDENTIAL_LOADED,
                    step,
                ));
            }
            "provider_smoke" => {
                if !auth_test_step_is_skipped(step) {
                    capabilities.push("provider_smoke");
                    capabilities.push("non_streaming_chat_completion");
                }
                expected.push(crate::live_tests::checkpoints::NON_STREAMING_CHAT_COMPLETION);
                stages.push(auth_test_step_stage(
                    crate::live_tests::checkpoints::NON_STREAMING_CHAT_COMPLETION,
                    step,
                ));
            }
            "tool_smoke" => {
                let tool_smoke_skipped = auth_test_step_is_skipped(step);
                if !tool_smoke_skipped {
                    capabilities.push("real_jcode_tool_smoke");
                }
                expected.push(crate::live_tests::checkpoints::TOOL_CALL_PARSE);
                expected.push(crate::live_tests::checkpoints::TOOL_EXECUTION_LOOP);
                expected.push(crate::live_tests::checkpoints::TOOL_RESULT_FOLLOWUP);
                expected.push(crate::live_tests::checkpoints::REAL_JCODE_TOOL_SMOKE);
                let stage = auth_test_step_stage(
                    crate::live_tests::checkpoints::REAL_JCODE_TOOL_SMOKE,
                    step,
                )
                .with_evidence("tool_name", serde_json::json!(AUTH_TEST_TOOL_NAME))
                .with_evidence("tool_command", serde_json::json!(AUTH_TEST_TOOL_COMMAND));
                stages.push(stage.clone());
                stages.push(auth_test_tool_derived_stage(
                    crate::live_tests::checkpoints::TOOL_CALL_PARSE,
                    step,
                ));
                stages.push(auth_test_tool_derived_stage(
                    crate::live_tests::checkpoints::TOOL_EXECUTION_LOOP,
                    step,
                ));
                stages.push(auth_test_tool_derived_stage(
                    crate::live_tests::checkpoints::TOOL_RESULT_FOLLOWUP,
                    step,
                ));
            }
            _ => {}
        }
    }

    if expected.is_empty() {
        return Ok(());
    }

    let result = if report.success {
        crate::live_tests::LiveVerificationResult::Passed
    } else {
        crate::live_tests::LiveVerificationResult::Failed
    };
    let (coverage_provider_id, coverage_provider_label) =
        auth_test_coverage_provider_identity(report);
    let mut event = crate::live_tests::LiveVerificationEvent::new(
        "auth_test_real_jcode_runtime",
        coverage_provider_id,
        coverage_provider_label,
        crate::live_tests::LiveVerificationAuth::non_secret("auth-test", None::<String>),
        result,
    )
    .with_expected_checkpoints(expected)
    .with_capabilities(capabilities)
    .with_stages(stages)
    .with_metadata(
        "checkpoint_taxonomy_version",
        serde_json::json!(crate::live_tests::CHECKPOINT_TAXONOMY_VERSION),
    )
    .with_metadata("auth_test_steps", serde_json::json!(report.steps));
    if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
        event = event.with_model(model.to_string());
    }
    crate::live_tests::append_event(&event)?;
    Ok(())
}

fn auth_test_coverage_provider_identity(report: &AuthTestProviderReport) -> (String, String) {
    if report.provider == "openai-compatible"
        && let Ok(profile_name) = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
    {
        let profile_name = profile_name.trim();
        if !profile_name.is_empty() {
            let label = crate::config::config()
                .providers
                .get(profile_name)
                .map(|profile| {
                    format!(
                        "{} (custom OpenAI-compatible: {})",
                        profile_name, profile.base_url
                    )
                })
                .unwrap_or_else(|| format!("{} (custom OpenAI-compatible)", profile_name));
            return (profile_name.to_string(), label);
        }
    }

    (report.provider.clone(), report.provider.clone())
}

fn auth_test_step_stage(
    checkpoint: &'static str,
    step: &AuthTestStepReport,
) -> crate::live_tests::LiveVerificationStage {
    let status = if auth_test_step_is_skipped(step) {
        crate::live_tests::LiveVerificationStageStatus::Skipped
    } else if step.ok {
        crate::live_tests::LiveVerificationStageStatus::Passed
    } else {
        crate::live_tests::LiveVerificationStageStatus::Failed
    };
    crate::live_tests::LiveVerificationStage::new(checkpoint, status)
        .with_evidence("auth_test_step", serde_json::json!(step.name))
        .with_evidence("detail", serde_json::json!(step.detail))
}

fn auth_test_step_is_skipped(step: &AuthTestStepReport) -> bool {
    // "Skipped: <reason>" or "Skipped by --no-smoke.", see `AuthTestSmokeKind`.
    step.detail.trim_start().starts_with("Skipped")
}

fn auth_test_tool_derived_stage(
    checkpoint: &'static str,
    step: &AuthTestStepReport,
) -> crate::live_tests::LiveVerificationStage {
    auth_test_step_stage(checkpoint, step).with_evidence(
        "derived_from",
        serde_json::json!(crate::live_tests::checkpoints::REAL_JCODE_TOOL_SMOKE),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_skipped_smoke_is_not_saved_as_passed() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let mut report = AuthTestProviderReport::new_generic("openrouter".into(), Vec::new());
        report.push_step("credential_probe", true, "Loaded.");
        for kind in [AuthTestSmokeKind::Provider, AuthTestSmokeKind::Tool] {
            report.push_step(kind.step_name(), true, kind.skipped_by_flag_detail());
            assert_eq!(
                auth_test_step_stage("smoke", report.steps.last().unwrap()).status,
                crate::live_tests::LiveVerificationStageStatus::Skipped
            );
        }
        persist_auth_test_report(&report, None);
        let saved = crate::auth::validation::get("openrouter").unwrap();
        assert!(saved.success);
        assert_eq!((saved.provider_smoke_ok, saved.tool_smoke_ok), (None, None));
    }
}
