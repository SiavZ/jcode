// Purpose: Verify that a queued build still matches the source, current version and installed binary before reloading.
// Invariants: Reject displaced or unvalidated builds and return the original rollback version only after all checks pass.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-build-support/src/lib.rs
// └── external: anyhow [runtime]
use super::{BuildRequest, Result, build};

impl BuildRequest {
    pub(super) fn reload_target(
        &self,
        source: &build::SourceState,
    ) -> Result<(String, Option<String>)> {
        let version = self
            .published_version
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Build has no published version. Reload skipped."))?;
        anyhow::ensure!(
            self.validated
                && self.built_source.as_ref() == Some(source)
                && build::read_current_version()?.as_deref() == Some(version)
                && jcode_build_support::local_binary_version(
                    &build::current_binary_path()?,
                    &source.version_label,
                )? == version,
            "The source or current build changed before reload. Reload skipped."
        );
        Ok((version.to_owned(), self.previous_current_version.clone()))
    }
}
