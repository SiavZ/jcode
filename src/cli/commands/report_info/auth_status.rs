// Purpose: Build and print the auth status and auth doctor reports.
// Invariants: Validation runs only when requested and has a time limit.
// Outbound module/file tree:
// src/cli/commands/report_info/auth_status.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── src/cli/auth_test.rs
use anyhow::Result;
use serde::Serialize;
use std::time::Duration;

const AUTH_DOCTOR_VALIDATION_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Serialize)]
pub(super) struct AuthStatusProviderReport {
    pub(super) id: String,
    pub(super) display_name: String,
    pub(super) status: String,
    pub(super) method: String,
    pub(super) health: String,
    pub(super) credential_source: String,
    pub(super) expiry_confidence: String,
    pub(super) refresh_support: String,
    pub(super) validation_method: String,
    pub(super) last_refresh: Option<String>,
    pub(super) validation: Option<String>,
    pub(super) auth_kind: String,
    pub(super) recommended: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthStatusReport {
    pub(super) any_available: bool,
    pub(super) providers: Vec<AuthStatusProviderReport>,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthDoctorProviderReport {
    pub(super) id: String,
    pub(super) display_name: String,
    pub(super) auth_kind: String,
    pub(super) recommended: bool,
    pub(super) status: String,
    pub(super) method: String,
    pub(super) health: String,
    pub(super) credential_source: String,
    pub(super) credential_source_detail: String,
    pub(super) expiry_confidence: String,
    pub(super) refresh_support: String,
    pub(super) validation_method: String,
    pub(super) last_refresh: Option<String>,
    pub(super) last_refresh_detail: Option<AuthDoctorRefreshDetail>,
    pub(super) validation: Option<String>,
    pub(super) validation_detail: Option<AuthDoctorValidationDetail>,
    pub(super) validation_result: Option<String>,
    pub(super) diagnostics: Vec<String>,
    pub(super) needs_attention: bool,
    pub(super) recommended_actions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthDoctorRefreshDetail {
    last_attempt_ms: i64,
    last_success_ms: Option<i64>,
    last_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthDoctorValidationDetail {
    checked_at_ms: i64,
    success: bool,
    provider_smoke_ok: Option<bool>,
    tool_smoke_ok: Option<bool>,
    stale: bool,
    summary: String,
}

#[derive(Debug, Serialize)]
pub(super) struct AuthDoctorReport {
    pub(super) checked_provider: Option<String>,
    pub(super) validate: bool,
    pub(super) any_issue: bool,
    pub(super) providers: Vec<AuthDoctorProviderReport>,
}

pub(in crate::cli::commands) fn run_auth_status_command(emit_json: bool) -> Result<()> {
    let report = build_auth_status_report();
    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for provider in report.providers {
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                provider.id,
                provider.status,
                provider.auth_kind,
                provider.method,
                provider.health,
                provider.validation.as_deref().unwrap_or("not validated")
            );
        }
    }

    Ok(())
}

pub(super) fn build_auth_status_report() -> AuthStatusReport {
    let status = crate::auth::AuthStatus::check();
    let validation = crate::auth::validation::load_all();
    let providers = crate::provider_catalog::auth_status_login_providers();
    let reports = providers
        .into_iter()
        .map(|provider| {
            let assessment = status.assessment_for_provider(provider);
            AuthStatusProviderReport {
                id: provider.id.to_string(),
                display_name: provider.display_name.to_string(),
                status: auth_state_label(assessment.state).to_string(),
                method: assessment.method_detail.clone(),
                health: assessment.health_summary(),
                credential_source: assessment.credential_source.label().to_string(),
                expiry_confidence: assessment.expiry_confidence.label().to_string(),
                refresh_support: assessment.refresh_support.label().to_string(),
                validation_method: assessment.validation_method.label().to_string(),
                last_refresh: assessment
                    .last_refresh
                    .as_ref()
                    .map(crate::auth::refresh_state::format_record_label),
                validation: validation
                    .get(provider.id)
                    .map(crate::auth::validation::format_record_label),
                auth_kind: provider.auth_kind.label().to_string(),
                recommended: provider.recommended,
            }
        })
        .collect::<Vec<_>>();

    AuthStatusReport {
        any_available: status.has_any_available(),
        providers: reports,
    }
}

pub(in crate::cli::commands) async fn run_auth_doctor_command(
    provider_arg: Option<&str>,
    validate: bool,
    emit_json: bool,
) -> Result<()> {
    let report = build_auth_doctor_report(provider_arg, validate).await?;

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    for (index, provider) in report.providers.iter().enumerate() {
        if index > 0 {
            println!();
        }
        println!("{} ({})", provider.display_name, provider.id);
        println!("auth_kind: {}", provider.auth_kind);
        println!("status: {}", provider.status);
        println!("method: {}", provider.method);
        println!("health: {}", provider.health);
        println!(
            "credential_source: {} ({})",
            provider.credential_source, provider.credential_source_detail
        );
        println!("expiry: {}", provider.expiry_confidence);
        println!("refresh: {}", provider.refresh_support);
        println!("validation_method: {}", provider.validation_method);
        println!(
            "last_refresh: {}",
            provider.last_refresh.as_deref().unwrap_or("not recorded")
        );
        println!(
            "validation: {}",
            provider.validation.as_deref().unwrap_or("not validated")
        );
        if let Some(validation_result) = provider.validation_result.as_deref() {
            println!("validation_run: {}", validation_result);
        }
        println!("needs_attention: {}", provider.needs_attention);
        if !provider.diagnostics.is_empty() {
            println!("diagnostics:");
            for diagnostic in &provider.diagnostics {
                println!("- {}", diagnostic);
            }
        }
        if !provider.recommended_actions.is_empty() {
            println!("next_steps:");
            for action in &provider.recommended_actions {
                println!("- {}", action);
            }
        }
    }

    Ok(())
}

pub(super) async fn build_auth_doctor_report(
    provider_arg: Option<&str>,
    validate: bool,
) -> Result<AuthDoctorReport> {
    let mut status = crate::auth::AuthStatus::check();
    let providers = select_auth_doctor_providers(provider_arg, &status)?;
    let mut reports = Vec::new();

    for provider in providers {
        let pre_validation_assessment = status.assessment_for_provider(provider);
        let validation_result = if validate && pre_validation_assessment.is_configured() {
            Some(run_auth_doctor_validation(provider).await)
        } else {
            None
        };
        if validation_result.is_some() {
            crate::auth::AuthStatus::invalidate_cache();
            status = crate::auth::AuthStatus::check();
        }
        let assessment = status.assessment_for_provider(provider);
        let validation = assessment
            .last_validation
            .as_ref()
            .map(crate::auth::validation::format_record_label);
        let validation_detail = assessment
            .last_validation
            .as_ref()
            .map(auth_doctor_validation_detail);
        let last_refresh = assessment
            .last_refresh
            .as_ref()
            .map(crate::auth::refresh_state::format_record_label);
        let last_refresh_detail =
            assessment
                .last_refresh
                .as_ref()
                .map(|record| AuthDoctorRefreshDetail {
                    last_attempt_ms: record.last_attempt_ms,
                    last_success_ms: record.last_success_ms,
                    last_error: record.last_error.clone(),
                });
        let recommended_actions = crate::auth::doctor::recommended_actions(
            provider,
            &assessment,
            validation_result.as_deref(),
        );
        let diagnostics =
            crate::auth::doctor::diagnostics(provider, &assessment, validation_result.as_deref());
        let method = assessment.method_detail.clone();
        let health = assessment.health_summary();
        let needs_attention =
            crate::auth::doctor::needs_attention(&assessment, validation_result.as_deref());

        reports.push(AuthDoctorProviderReport {
            id: provider.id.to_string(),
            display_name: provider.display_name.to_string(),
            auth_kind: provider.auth_kind.label().to_string(),
            recommended: provider.recommended,
            status: auth_state_label(assessment.state).to_string(),
            method,
            health,
            credential_source: assessment.credential_source.label().to_string(),
            credential_source_detail: assessment.credential_source_detail.clone(),
            expiry_confidence: assessment.expiry_confidence.label().to_string(),
            refresh_support: assessment.refresh_support.label().to_string(),
            validation_method: assessment.validation_method.label().to_string(),
            last_refresh,
            last_refresh_detail,
            validation,
            validation_detail,
            validation_result,
            diagnostics,
            needs_attention,
            recommended_actions,
        });
    }

    Ok(AuthDoctorReport {
        checked_provider: provider_arg.map(str::to_string),
        validate,
        any_issue: reports.iter().any(|provider| provider.needs_attention),
        providers: reports,
    })
}

async fn run_auth_doctor_validation(
    provider: crate::provider_catalog::LoginProviderDescriptor,
) -> String {
    match tokio::time::timeout(
        Duration::from_secs(AUTH_DOCTOR_VALIDATION_TIMEOUT_SECS),
        crate::cli::auth_test::run_post_login_validation_quiet(provider),
    )
    .await
    {
        Ok(Ok(())) => "validation passed".to_string(),
        Ok(Err(err)) => err.to_string(),
        Err(_) => format!(
            "validation timed out after {}s; run `jcode auth-test --provider {}` for detailed output",
            AUTH_DOCTOR_VALIDATION_TIMEOUT_SECS, provider.id
        ),
    }
}

fn auth_doctor_validation_detail(
    record: &crate::auth::validation::ProviderValidationRecord,
) -> AuthDoctorValidationDetail {
    AuthDoctorValidationDetail {
        checked_at_ms: record.checked_at_ms,
        success: record.success,
        provider_smoke_ok: record.provider_smoke_ok,
        tool_smoke_ok: record.tool_smoke_ok,
        stale: crate::auth::doctor::validation_is_stale(record.checked_at_ms),
        summary: record.summary.clone(),
    }
}

fn select_auth_doctor_providers(
    provider_arg: Option<&str>,
    status: &crate::auth::AuthStatus,
) -> Result<Vec<crate::provider_catalog::LoginProviderDescriptor>> {
    if let Some(provider_arg) = provider_arg {
        let provider =
            crate::provider_catalog::resolve_login_provider(provider_arg).ok_or_else(|| {
                anyhow::anyhow!(
                    "Unknown provider '{}'. Use `jcode provider list` to see valid provider ids.",
                    provider_arg
                )
            })?;
        return Ok(vec![provider]);
    }

    let configured = crate::provider_catalog::auth_status_login_providers()
        .into_iter()
        .filter(|provider| status.assessment_for_provider(*provider).is_configured())
        .collect::<Vec<_>>();
    if configured.is_empty() {
        Ok(crate::provider_catalog::auth_status_login_providers().to_vec())
    } else {
        Ok(configured)
    }
}

fn auth_state_label(state: crate::auth::AuthState) -> &'static str {
    match state {
        crate::auth::AuthState::Available => "available",
        crate::auth::AuthState::Expired => "expired",
        crate::auth::AuthState::NotConfigured => "not_configured",
    }
}
