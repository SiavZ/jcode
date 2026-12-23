// Purpose: Describe external sign-ins, collect review choices and summarize import results for CLI and UI callers.
// Invariants: Keep detection separate from approval and validate one-based selections before import.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/render_markdown_tests.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/render_markdown_tests.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden/golden_screens.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// └── src/cli/dispatch/login_command.rs
//! External-auth-source review and auto-import flow.
//!
//! Discovers credentials left behind by other tools (Claude Code, Codex,
//! Copilot, Cursor, Gemini CLI, ...), asks the user to approve trusting them,
//! and imports approved sources. This is provider/auth domain logic that
//! depends only on core modules (`auth`, `config`, `provider`,
//! `provider_catalog`), so it lives in the core layer and can be driven by
//! both the CLI login flow and the TUI auth UI.

use anyhow::Result;
use std::io::{self, IsTerminal, Write};

use crate::auth;

mod import;
mod validation;
pub use import::{
    maybe_run_external_auth_auto_import_flow, pending_external_auth_review_candidates,
    provider_connected_in_jcode, run_external_auth_auto_import_candidates,
    run_external_auth_import_candidates_preserving_existing,
};

pub fn can_prompt_for_external_auth() -> bool {
    std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal()
        && jcode_env::var("JCODE_NON_INTERACTIVE").is_err()
}

pub fn external_auth_blocked_message(
    provider_name: &str,
    source_name: &str,
    path: &std::path::Path,
    login_hint: &str,
) -> String {
    format!(
        "Found existing {} credentials from {} at {} but jcode will not read them without confirmation. Re-run in an interactive terminal to approve this auth source for future jcode sessions, or run `{}`.",
        provider_name,
        source_name,
        path.display(),
        login_hint
    )
}

pub fn prompt_to_trust_external_auth(
    provider_name: &str,
    source_name: &str,
    path: &std::path::Path,
) -> Result<bool> {
    eprintln!();
    eprintln!(
        "Found existing {} credentials from {} at {}.",
        provider_name,
        source_name,
        path.display()
    );
    eprintln!("jcode will only read that source in place after you approve it.");
    eprintln!("It will not move, delete, or rewrite the original auth there.");
    eprint!("Trust this auth source for future jcode sessions? [y/N]: ");
    io::stderr().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExternalAuthReviewAction {
    SharedExternal(auth::external::ExternalAuthSource),
    CodexLegacy,
    ClaudeCode,
    /// Claude Code's native credentials (macOS Keychain item or
    /// `CLAUDE_CODE_OAUTH_TOKEN` env var), which have no stable on-disk path.
    ClaudeCodeNative,
    GeminiCli,
    Copilot(auth::copilot::ExternalCopilotAuthSource),
    Cursor(auth::cursor::ExternalCursorAuthSource),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAuthReviewCandidate {
    pub(crate) provider_summary: String,
    pub(crate) source_name: String,
    pub(crate) path: std::path::PathBuf,
    action: ExternalAuthReviewAction,
}

// Read-only accessors. Kept available outside tests so onboarding/UI can
// summarize detected import candidates (e.g. for the first-run welcome card).
impl ExternalAuthReviewCandidate {
    pub fn provider_summary(&self) -> &str {
        &self.provider_summary
    }

    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// Canonical Jcode provider ids (`claude`, `openai`, ...) this source would
    /// sign in, matching `jcode auth status --json` ids. Lets a UI tell which
    /// detected logins Jcode already has.
    pub fn provider_ids(&self) -> Vec<&'static str> {
        self.provider_summary
            .split(',')
            .filter_map(|label| provider_id_for_label(label.trim()))
            .collect()
    }

    /// Where the detected credential lives, for display only.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Build a synthetic candidate for tests / UI fixtures. The resulting
    /// candidate points at the legacy Codex action so it can be summarized and
    /// rendered, but is not expected to actually import successfully.
    #[doc(hidden)]
    pub fn fixture(provider_summary: impl Into<String>, source_name: impl Into<String>) -> Self {
        Self {
            provider_summary: provider_summary.into(),
            source_name: source_name.into(),
            path: std::path::PathBuf::from("/dev/null"),
            action: ExternalAuthReviewAction::CodexLegacy,
        }
    }
}

impl ExternalAuthReviewCandidate {
    /// Coarse telemetry `(provider, method)` labels for the providers this
    /// candidate activates on a successful import. Used by the onboarding flow
    /// to record `auth_success` so auto-imported logins show up in the
    /// activation funnel (they previously did not, because auto-import never
    /// flows through the manual `pending_login` telemetry path).
    ///
    /// The method is reported as `"import"` so import-driven activation can be
    /// distinguished from manual login in the funnel.
    pub fn telemetry_auth_labels(&self) -> Vec<(&'static str, &'static str)> {
        const METHOD: &str = "import";
        match &self.action {
            ExternalAuthReviewAction::CodexLegacy => vec![("openai", METHOD)],
            ExternalAuthReviewAction::ClaudeCode => vec![("claude", METHOD)],
            ExternalAuthReviewAction::ClaudeCodeNative => vec![("claude", METHOD)],
            ExternalAuthReviewAction::GeminiCli => vec![("gemini", METHOD)],
            ExternalAuthReviewAction::Copilot(_) => vec![("copilot", METHOD)],
            ExternalAuthReviewAction::Cursor(_) => vec![("cursor", METHOD)],
            ExternalAuthReviewAction::SharedExternal(source) => {
                auth::external::source_provider_labels(*source)
                    .into_iter()
                    .filter_map(|label| {
                        telemetry_provider_id_for_label(label).map(|id| (id, METHOD))
                    })
                    .collect()
            }
        }
    }
}

/// Map a human-facing provider label (as produced by
/// [`auth::external::source_provider_labels`]) to the canonical telemetry
/// provider id used by the activation funnel.
fn telemetry_provider_id_for_label(label: &str) -> Option<&'static str> {
    provider_id_for_label(label).filter(|id| *id != "cursor")
}

fn provider_id_for_label(label: &str) -> Option<&'static str> {
    match label {
        "Cursor" => Some("cursor"),
        "OpenAI/Codex" => Some("openai"),
        "Claude" => Some("claude"),
        "Gemini" => Some("gemini"),
        "Antigravity" => Some("antigravity"),
        "GitHub Copilot" => Some("copilot"),
        "OpenRouter/API-key providers" => Some("openrouter"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAuthAutoImportOutcome {
    pub imported: usize,
    pub messages: Vec<String>,
    /// Coarse `(provider, method)` telemetry labels for each provider that was
    /// successfully imported, so callers can record `auth_success` for the
    /// activation funnel. May contain more entries than `imported` when a
    /// single source carries multiple providers.
    pub imported_auth_labels: Vec<(&'static str, &'static str)>,
}

impl ExternalAuthAutoImportOutcome {
    /// Provider to activate after a successful multi-source import. This mirrors
    /// jcode's global provider preference: Anthropic first, then OpenAI, followed
    /// by the remaining supported providers. The precise OAuth/API-key variant
    /// is resolved from `AuthStatus` by the caller when possible.
    pub fn preferred_activation_provider(&self) -> Option<&'static str> {
        const ORDER: &[&str] = &[
            "claude",
            "openai",
            "copilot",
            "gemini",
            "cursor",
            "antigravity",
            "openrouter",
        ];
        ORDER.iter().copied().find(|provider| {
            self.imported_auth_labels
                .iter()
                .any(|(imported, _)| imported == provider)
        })
    }

    pub fn render_markdown(&self) -> String {
        if self.messages.is_empty() {
            return "No external logins were imported.".to_string();
        }

        // Messages are tagged with a leading "✓"/"✕" marker by the importer.
        let imported: Vec<&String> = self
            .messages
            .iter()
            .filter(|m| m.starts_with('✓'))
            .collect();
        let skipped: Vec<&String> = self
            .messages
            .iter()
            .filter(|m| m.starts_with('✕'))
            .collect();

        let mut out = String::from("**Logins imported**\n");
        out.push('\n');
        if imported.is_empty() {
            out.push_str("No logins could be imported.");
        } else {
            out.push_str(&format!(
                "Reusing {} existing login{}:",
                imported.len(),
                if imported.len() == 1 { "" } else { "s" }
            ));
        }
        for line in &imported {
            out.push_str("\n- ");
            out.push_str(line.trim_start_matches('✓').trim());
        }

        if !skipped.is_empty() {
            out.push_str(&format!(
                "\n\nSkipped {} source{}:",
                skipped.len(),
                if skipped.len() == 1 { "" } else { "s" }
            ));
            for line in &skipped {
                out.push_str("\n- ");
                out.push_str(line.trim_start_matches('✕').trim());
            }
        }

        out
    }
}

/// Every importable login from another tool on this machine, whether or not
/// jcode already trusts it. This is what a brand-new jcode install would find,
/// so onboarding rehearsals use it to show the real first-run screen on a
/// machine where jcode is already set up. Importing an already-trusted
/// candidate is a no-op, so offering these is safe.
pub fn detected_external_auth_review_candidates() -> Result<Vec<ExternalAuthReviewCandidate>> {
    let mut candidates = Vec::new();

    for source in auth::external::detected_sources() {
        let provider_summary = auth::external::source_provider_labels(source).join(", ");
        if provider_summary.is_empty() {
            continue;
        }
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary,
            source_name: source.display_name().to_string(),
            path: source.path()?,
            action: ExternalAuthReviewAction::SharedExternal(source),
        });
    }

    if auth::codex::legacy_auth_source_exists() {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "OpenAI/Codex".to_string(),
            source_name: "Codex auth.json".to_string(),
            path: auth::codex::legacy_auth_file_path()?,
            action: ExternalAuthReviewAction::CodexLegacy,
        });
    }

    if let Some(source) = auth::claude::preferred_external_auth_source()
        && matches!(source, auth::claude::ExternalClaudeAuthSource::ClaudeCode)
    {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "Claude".to_string(),
            source_name: source.display_name().to_string(),
            path: source.path()?,
            action: ExternalAuthReviewAction::ClaudeCode,
        });
    }

    // Claude Code's native credentials live in the macOS Keychain (or the
    // CLAUDE_CODE_OAUTH_TOKEN env var), not in the JSON file. Offer them when
    // the JSON file was not already detected above, so macOS users (where the
    // file usually does not exist) can still import their Claude login.
    if !candidates
        .iter()
        .any(|candidate| matches!(candidate.action, ExternalAuthReviewAction::ClaudeCode))
        && auth::claude::native_credentials_present()
    {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "Claude".to_string(),
            source_name: auth::claude::native_source_display_name().to_string(),
            path: auth::claude::native_source_path_hint(),
            action: ExternalAuthReviewAction::ClaudeCodeNative,
        });
    }

    if auth::gemini::gemini_cli_oauth_path()
        .map(|path| path.exists())
        .unwrap_or(false)
    {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "Gemini".to_string(),
            source_name: "Gemini CLI".to_string(),
            path: auth::gemini::gemini_cli_oauth_path()?,
            action: ExternalAuthReviewAction::GeminiCli,
        });
    }

    if let Some(source) = auth::copilot::preferred_external_auth_source()
        && !matches!(
            source,
            auth::copilot::ExternalCopilotAuthSource::OpenCodeAuth
                | auth::copilot::ExternalCopilotAuthSource::PiAuth
        )
    {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "GitHub Copilot".to_string(),
            source_name: source.display_name().to_string(),
            path: source.path(),
            action: ExternalAuthReviewAction::Copilot(source),
        });
    }

    if let Some(source) = auth::cursor::preferred_external_auth_source() {
        candidates.push(ExternalAuthReviewCandidate {
            provider_summary: "Cursor".to_string(),
            source_name: source.display_name().to_string(),
            path: source.path()?,
            action: ExternalAuthReviewAction::Cursor(source),
        });
    }

    Ok(candidates)
}

pub fn parse_external_auth_review_selection(input: &str, count: usize) -> Result<Vec<usize>> {
    let trimmed = input.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "n" | "no" | "none" | "skip"
        )
    {
        return Ok(Vec::new());
    }
    if matches!(trimmed.to_ascii_lowercase().as_str(), "a" | "all") {
        return Ok((0..count).collect());
    }

    let mut selected = Vec::new();
    for part in trimmed.split(|c: char| c == ',' || c.is_whitespace()) {
        let value = part.trim();
        if value.is_empty() {
            continue;
        }
        let index: usize = value.parse().map_err(|_| {
            anyhow::anyhow!(
                "Invalid selection '{}'. Enter numbers like 1,3 or 'a' for all.",
                value
            )
        })?;
        if index == 0 || index > count {
            anyhow::bail!(
                "Selection '{}' is out of range. Enter 1-{} or 'a' for all.",
                index,
                count
            );
        }
        let zero_based = index - 1;
        if !selected.contains(&zero_based) {
            selected.push(zero_based);
        }
    }
    Ok(selected)
}

fn prompt_to_review_external_auth_sources(
    candidates: &[ExternalAuthReviewCandidate],
) -> Result<Vec<usize>> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    eprintln!();
    eprintln!("Found existing logins that jcode can reuse.");
    eprintln!("Nothing has been imported yet.");
    eprintln!(
        "Approve the sources you want jcode to read in place; rejected sources stay untouched."
    );
    eprintln!();

    for (index, candidate) in candidates.iter().enumerate() {
        eprintln!(
            "  {}. {:<22} via {}",
            index + 1,
            candidate.provider_summary,
            candidate.source_name
        );
        eprintln!("     {}", candidate.path.display());
    }

    eprintln!();
    eprint!("Approve sources [a=all, Enter=skip, example: 1,3]: ");
    io::stderr().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    parse_external_auth_review_selection(&input, candidates.len())
}

pub fn format_external_auth_review_candidates_markdown(
    candidates: &[ExternalAuthReviewCandidate],
) -> String {
    let mut message = String::from(
        "**Auto Import Existing Logins**\n\nFound existing logins that jcode can reuse. Nothing has been imported yet.\n\nReply with `a` to approve all, `1,3` to approve specific sources, or `/cancel` to abort.\n",
    );
    for (index, candidate) in candidates.iter().enumerate() {
        message.push_str(&format!(
            "\n{}. **{}** via {}\n   - `{}`\n",
            index + 1,
            candidate.provider_summary,
            candidate.source_name,
            candidate.path.display()
        ));
    }
    message
}

#[cfg(test)]
mod render_markdown_tests;
#[cfg(test)]
mod rerun_safety_tests;
