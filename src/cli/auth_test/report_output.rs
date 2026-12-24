// Purpose: Print auth test reports and label named provider profiles.
// Invariants: A named profile is shown by its own name.
// Outbound module/file tree:
// src/cli/auth_test/report_output.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── src/cli/auth_test.rs
// └── src/cli/auth_test/types.rs
use super::*;

/// Display label for a report.
///
/// A named provider profile runs on the generic `openai-compatible` runtime, so
/// `report.provider` is the runtime slot rather than the thing the user asked
/// about. Naming the profile keeps the verdict attributable: #712 was a whole
/// class of confusion about which target a result actually described.
fn auth_test_report_label(report: &AuthTestProviderReport) -> String {
    if report.provider == "openai-compatible"
        && let Ok(profile) = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
        && !profile.trim().is_empty()
    {
        return format!("{} (openai-compatible profile)", profile.trim());
    }
    report.provider.clone()
}

pub(super) fn print_auth_test_reports(reports: &[AuthTestProviderReport]) {
    for report in reports {
        println!("=== auth-test: {} ===", auth_test_report_label(report));
        if !report.credential_paths.is_empty() {
            println!("credential paths:");
            for path in &report.credential_paths {
                println!("  - {}", path);
            }
        }
        for step in &report.steps {
            let marker = if step.ok { "✓" } else { "✗" };
            println!("{} {} — {}", marker, step.name, step.detail);
        }
        if let Some(output) = report.smoke_output.as_deref() {
            println!("smoke output: {}", output);
        }
        if let Some(output) = report.tool_smoke_output.as_deref() {
            println!("tool smoke output: {}", output);
        }
        println!("result: {}\n", if report.success { "PASS" } else { "FAIL" });
    }
}

#[cfg(test)]
mod report_label_tests {
    use super::*;

    fn report(provider: &str) -> AuthTestProviderReport {
        AuthTestProviderReport {
            provider: provider.to_string(),
            credential_paths: Vec::new(),
            steps: Vec::new(),
            smoke_output: None,
            tool_smoke_output: None,
            success: true,
        }
    }

    /// #712: a named profile runs on the generic openai-compatible runtime, so
    /// the report used to be headed "openai-compatible" no matter which profile
    /// the user selected. The verdict was then unattributable to a target.
    #[test]
    fn named_profile_is_named_in_the_report_header() {
        let _guard = crate::storage::lock_test_env();
        let saved = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE").ok();

        crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", "company-gateway");
        let label = auth_test_report_label(&report("openai-compatible"));
        assert!(
            label.contains("company-gateway"),
            "report header hid the profile: {label}"
        );

        // A builtin provider must be unaffected even while a profile is set.
        assert_eq!(auth_test_report_label(&report("deepseek")), "deepseek");

        crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE");
        assert_eq!(
            auth_test_report_label(&report("openai-compatible")),
            "openai-compatible",
            "without a profile the generic slot keeps its own name"
        );

        match saved {
            Some(value) => crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", value),
            None => crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE"),
        }
    }
}
