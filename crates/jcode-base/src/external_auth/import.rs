// Purpose: Approve chosen sources, validate imports and protect existing provider logins on reruns.
// Invariants: Roll back only grants created by the failed attempt and invalidate cached authentication status after changes.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/config_trust.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/logging.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/render_markdown_tests.rs
// └── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
use super::validation::validate_external_auth_review_candidate;
use super::*;

/// Logins from other tools that jcode could import and has not been told to
/// trust yet. This is what first-run onboarding offers.
pub fn pending_external_auth_review_candidates() -> Result<Vec<ExternalAuthReviewCandidate>> {
    Ok(detected_external_auth_review_candidates()?
        .into_iter()
        .filter(|candidate| !external_auth_review_candidate_trusted(candidate))
        .collect())
}

/// Whether jcode already trusts this candidate's source. Imports use this to
/// stay idempotent: re-running onboarding (or importing again) must never undo
/// or duplicate a decision the user already made.
fn external_auth_review_candidate_trusted(candidate: &ExternalAuthReviewCandidate) -> bool {
    use crate::config::Config;
    match candidate.action {
        ExternalAuthReviewAction::SharedExternal(source) => auth::external::source_allowed(source),
        ExternalAuthReviewAction::CodexLegacy => auth::codex::legacy_auth_allowed(),
        ExternalAuthReviewAction::ClaudeCode => Config::external_auth_source_allowed_for_path(
            auth::claude::CLAUDE_CODE_AUTH_SOURCE_ID,
            &candidate.path,
        ),
        ExternalAuthReviewAction::ClaudeCodeNative => auth::claude::native_source_allowed(),
        ExternalAuthReviewAction::GeminiCli => Config::external_auth_source_allowed_for_path(
            auth::gemini::GEMINI_CLI_AUTH_SOURCE_ID,
            &candidate.path,
        ),
        ExternalAuthReviewAction::Copilot(source) => {
            Config::external_auth_source_allowed_for_path(source.source_id(), &candidate.path)
        }
        ExternalAuthReviewAction::Cursor(source) => {
            Config::external_auth_source_allowed_for_path(source.source_id(), &candidate.path)
        }
    }
}

fn approve_external_auth_review_candidate(
    candidate: &ExternalAuthReviewCandidate,
    already_trusted: bool,
) -> Result<()> {
    if already_trusted {
        // Nothing to record, and re-snapshotting native credentials would
        // rewrite an account the user already has.
        return Ok(());
    }
    match candidate.action {
        ExternalAuthReviewAction::SharedExternal(source) => {
            auth::external::trust_external_auth_source(source)?
        }
        ExternalAuthReviewAction::CodexLegacy => auth::codex::trust_legacy_auth_for_future_use()?,
        ExternalAuthReviewAction::ClaudeCode => auth::claude::trust_external_auth_source(
            auth::claude::ExternalClaudeAuthSource::ClaudeCode,
        )?,
        ExternalAuthReviewAction::ClaudeCodeNative => {
            // Trust, then snapshot the Keychain/env credentials into jcode's own
            // auth.json so future loads and refreshes do not depend on the
            // (possibly prompting) Keychain. A successful trust with a failed
            // copy still leaves the env-token path usable.
            auth::claude::trust_native_source()?;
            if let Err(err) = auth::claude::import_native_credentials_into_account() {
                crate::logging::warn(&format!(
                    "Trusted Claude Code native credentials but could not snapshot them into jcode: {err}"
                ));
            }
        }
        ExternalAuthReviewAction::GeminiCli => auth::gemini::trust_cli_auth_for_future_use()?,
        ExternalAuthReviewAction::Copilot(source) => {
            auth::copilot::trust_external_auth_source(source)?
        }
        ExternalAuthReviewAction::Cursor(source) => {
            auth::cursor::trust_external_auth_source(source)?
        }
    }
    Ok(())
}

fn revoke_external_auth_review_candidate(candidate: &ExternalAuthReviewCandidate) -> Result<()> {
    match candidate.action {
        ExternalAuthReviewAction::SharedExternal(source) => {
            crate::config::Config::revoke_external_auth_source_for_path(
                source.source_id(),
                &candidate.path,
            )?
        }
        ExternalAuthReviewAction::CodexLegacy => {
            crate::config::Config::revoke_external_auth_source_for_path(
                auth::codex::LEGACY_CODEX_AUTH_SOURCE_ID,
                &candidate.path,
            )?
        }
        ExternalAuthReviewAction::ClaudeCode => {
            crate::config::Config::revoke_external_auth_source_for_path(
                auth::claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                &candidate.path,
            )?
        }
        ExternalAuthReviewAction::ClaudeCodeNative => {
            crate::config::Config::revoke_external_auth_source(
                auth::claude::CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID,
            )?
        }
        ExternalAuthReviewAction::GeminiCli => {
            crate::config::Config::revoke_external_auth_source_for_path(
                auth::gemini::GEMINI_CLI_AUTH_SOURCE_ID,
                &candidate.path,
            )?
        }
        ExternalAuthReviewAction::Copilot(source) => {
            crate::config::Config::revoke_external_auth_source_for_path(
                source.source_id(),
                &candidate.path,
            )?
        }
        ExternalAuthReviewAction::Cursor(source) => {
            crate::config::Config::revoke_external_auth_source_for_path(
                source.source_id(),
                &candidate.path,
            )?
        }
    }
    Ok(())
}

pub async fn maybe_run_external_auth_auto_import_flow() -> Result<Option<usize>> {
    if !can_prompt_for_external_auth() {
        return Ok(None);
    }

    let candidates = pending_external_auth_review_candidates()?;
    if candidates.is_empty() {
        return Ok(None);
    }

    let selected = prompt_to_review_external_auth_sources(&candidates)?;
    let outcome = run_external_auth_auto_import_candidates(&candidates, &selected).await?;
    for line in &outcome.messages {
        eprintln!("{}", line);
    }
    auth::AuthStatus::invalidate_cache();
    Ok(Some(outcome.imported))
}

pub async fn run_external_auth_auto_import_candidates(
    candidates: &[ExternalAuthReviewCandidate],
    selected: &[usize],
) -> Result<ExternalAuthAutoImportOutcome> {
    let mut outcome = ExternalAuthAutoImportOutcome {
        imported: 0,
        messages: Vec::new(),
        imported_auth_labels: Vec::new(),
    };

    for &index in selected {
        let Some(candidate) = candidates.get(index) else {
            continue;
        };
        let already_trusted = external_auth_review_candidate_trusted(candidate);
        if let Err(err) = approve_external_auth_review_candidate(candidate, already_trusted) {
            outcome.messages.push(format!(
                "✕ {} (from {}): {}",
                candidate.provider_summary, candidate.source_name, err
            ));
            continue;
        }
        match validate_external_auth_review_candidate(candidate).await {
            Ok((detail, labels)) => {
                outcome.imported += 1;
                outcome.imported_auth_labels.extend(labels);
                outcome.messages.push(format!(
                    "✓ {} (from {}): {}",
                    candidate.provider_summary, candidate.source_name, detail
                ));
            }
            Err(err) => {
                // Only undo trust this import added. Revoking a source the user
                // trusted before would silently sign them out of it.
                if !already_trusted {
                    let _ = revoke_external_auth_review_candidate(candidate);
                }
                outcome.messages.push(format!(
                    "✕ {} (from {}): {}",
                    candidate.provider_summary, candidate.source_name, err
                ));
            }
        }
    }

    auth::AuthStatus::invalidate_cache();
    Ok(outcome)
}

/// Whether Jcode already has a usable login for a canonical provider id, as
/// returned by [`ExternalAuthReviewCandidate::provider_ids`]. API keys do not
/// count for the OAuth providers, since importing an OAuth login adds to them.
pub fn provider_connected_in_jcode(status: &auth::AuthStatus, provider_id: &str) -> bool {
    use auth::AuthState::Available;
    match provider_id {
        "claude" => status.anthropic.oauth_state == Available,
        "openai" => status.openai_has_oauth && status.openai_oauth_state == Available,
        "gemini" => status.gemini == Available,
        "antigravity" => status.antigravity == Available,
        "copilot" => status.copilot == Available,
        "cursor" => status.cursor == Available,
        "openrouter" => status.openrouter == Available,
        _ => false,
    }
}

/// Like [`run_external_auth_auto_import_candidates`], but never lets an
/// imported source shadow a login Jcode already has. Connection state is
/// re-read at import time, and any selected source that would touch an
/// already connected provider is left alone. Those count as usable (the user
/// asked for that login and Jcode has it), so re-running onboarding on a set-up
/// install succeeds without asking the user to sign in again.
pub async fn run_external_auth_import_candidates_preserving_existing(
    candidates: &[ExternalAuthReviewCandidate],
    selected: &[usize],
) -> Result<ExternalAuthAutoImportOutcome> {
    auth::AuthStatus::invalidate_cache();
    let status = auth::AuthStatus::check();
    let mut kept = Vec::new();
    let mut already_connected = Vec::new();
    for &index in selected {
        let Some(candidate) = candidates.get(index) else {
            continue;
        };
        if candidate
            .provider_ids()
            .iter()
            .any(|id| provider_connected_in_jcode(&status, id))
        {
            already_connected.push(format!(
                "✓ {} (from {}): already connected in jcode, kept the existing login",
                candidate.provider_summary, candidate.source_name
            ));
        } else {
            kept.push(index);
        }
    }
    let mut outcome = run_external_auth_auto_import_candidates(candidates, &kept).await?;
    outcome.imported += already_connected.len();
    outcome.messages.extend(already_connected);
    Ok(outcome)
}
