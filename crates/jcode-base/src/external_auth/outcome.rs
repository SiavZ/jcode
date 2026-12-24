// Purpose: Hold the result of an external sign-in import, choose the provider to activate and render the summary.
// Invariants: Prefer providers in the fixed activation order and list skipped sources apart from imported ones.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth/outcome.rs
// └── none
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
