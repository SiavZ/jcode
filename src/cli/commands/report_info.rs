// Purpose: Print the version report and register the auth, provider and usage reports.
// Invariants: JSON field names are a public contract.
// Outbound module/file tree:
// src/cli/commands/report_info.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── src/cli/commands/report_info/auth_status.rs
// ├── src/cli/commands/report_info/providers.rs
// ├── src/cli/commands/report_info/tests.rs
// └── src/cli/commands/report_info/usage.rs
use anyhow::Result;
use serde::Serialize;

mod auth_status;
mod providers;
mod usage;

pub(super) use auth_status::{run_auth_doctor_command, run_auth_status_command};
#[cfg(test)]
pub(super) use providers::list_cli_providers;
pub(super) use providers::{run_provider_current_command, run_provider_list_command};
pub(super) use usage::run_usage_command;

// `tests` reaches these through `use super::*`.
#[cfg(test)]
use auth_status::{
    AuthDoctorProviderReport, AuthDoctorReport, AuthStatusProviderReport, AuthStatusReport,
    build_auth_doctor_report, build_auth_status_report,
};
#[cfg(test)]
use usage::{banked_reset_report, usage_provider_report};

#[derive(Debug, Serialize)]
pub(super) struct VersionReport {
    pub(super) version: String,
    pub(super) semver: String,
    pub(super) base_semver: String,
    pub(super) update_semver: String,
    pub(super) git_hash: String,
    pub(super) git_tag: String,
    pub(super) build_time: String,
    pub(super) git_date: String,
    pub(super) release_build: bool,
}

pub(super) fn run_version_command(emit_json: bool) -> Result<()> {
    let report = VersionReport {
        version: jcode_build_meta::version().to_string(),
        semver: jcode_build_meta::semver().to_string(),
        base_semver: jcode_build_meta::base_semver().to_string(),
        update_semver: jcode_build_meta::update_semver().to_string(),
        git_hash: jcode_build_meta::git_hash().to_string(),
        git_tag: jcode_build_meta::git_tag().to_string(),
        build_time: crate::build::current_binary_build_time_string()
            .unwrap_or_else(|| "unknown".to_string()),
        git_date: jcode_build_meta::git_date().to_string(),
        release_build: jcode_build_meta::is_release_build(),
    };

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("version\t{}", report.version);
        println!("semver\t{}", report.semver);
        println!("base_semver\t{}", report.base_semver);
        println!("update_semver\t{}", report.update_semver);
        println!("git_hash\t{}", report.git_hash);
        println!("git_tag\t{}", report.git_tag);
        println!("build_time\t{}", report.build_time);
        println!("git_date\t{}", report.git_date);
        println!("release_build\t{}", report.release_build);
    }

    Ok(())
}

#[cfg(test)]
mod tests;
