// Purpose: Parse role launch options and render skill lists and per-account quota summaries.
// Invariants: Reject unsupported resume flags and display masked names with remaining quota bounded to valid percentages.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_commands_helpers_01.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_commands_helpers_01.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// └── crates/jcode-app-core/src/server/runtime_commands/tests.rs
use anyhow::{Result, bail};
use serde_json::Value;

pub(super) fn role_args(
    args: &[String],
    default_label: &str,
) -> Result<(Option<String>, String, String)> {
    let mut model = None;
    let mut label = default_label.to_string();
    let mut index = 0;
    if let Some(first) = args.first()
        && let Some((provider, _)) = first.split_once(':')
        && matches!(
            provider,
            "openai"
                | "openai-api"
                | "claude"
                | "anthropic"
                | "openrouter"
                | "gemini"
                | "copilot"
                | "cursor"
                | "bedrock"
                | "azure"
                | "grok"
        )
    {
        model = Some(first.clone());
        index = 1;
    }
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "--model" | "--type" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| anyhow::anyhow!("Missing value for {arg}"))?;
                if arg == "--model" {
                    model = Some(value.clone());
                } else {
                    label = value.clone();
                }
                index += 2;
            }
            "--continue" => bail!(
                "Resuming an existing subagent is unavailable here. Use the swarm resume command for that session."
            ),
            flag if flag.starts_with("--") => bail!("Unknown role launch option {flag}"),
            _ => break,
        }
    }
    Ok((model, label, args[index..].join(" ")))
}

pub(super) fn skills_report(data: &Value) -> String {
    let mut report = String::from("## Loaded skills\n\n");
    let loaded = data["skills"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if loaded.is_empty() {
        report.push_str("No skills loaded. Add skills under `~/.jcode/skills/<name>/SKILL.md` or the workspace `.jcode/skills`.\n");
    }
    for skill in loaded {
        let name = skill["name"].as_str().unwrap_or("");
        let active = if data["active_skill"].as_str() == Some(name) {
            " (active)"
        } else {
            ""
        };
        report.push_str(&format!(
            "- **/{name}{active}**: {}\n  Path: `{}`\n",
            skill["description"].as_str().unwrap_or(""),
            skill["path"].as_str().unwrap_or("")
        ));
    }
    report.push_str("\n## Endorsed skills (recommended by Jcode)\n\n");
    for skill in data["endorsed"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        report.push_str(&format!(
            "- **/{}** [{}]: {}\n  Category: {}. Source: {}\n",
            skill["name"].as_str().unwrap_or(""),
            if skill["installed"] == true {
                "installed"
            } else {
                "not installed"
            },
            skill["description"].as_str().unwrap_or(""),
            skill["category"].as_str().unwrap_or(""),
            skill["source"].as_str().unwrap_or("")
        ));
        if skill["installed"] != true
            && let Some(install) = skill["install"].as_str()
        {
            report.push_str(&format!("  Install: `{install}`\n"));
        }
    }
    report.push_str("\nActivate a loaded skill using its slash command. Manage skills with the `skill_manage` tool.\n");
    report
}

pub(in crate::server) fn usage_report(
    anthropic: &[crate::protocol::AccountUsageSnapshot],
    openai: &[crate::protocol::AccountUsageSnapshot],
) -> String {
    let left = |ratio: Option<f32>| {
        ratio.map(|r| format!("{:.0}% left", ((1.0 - r) * 100.0).clamp(0.0, 100.0)))
    };
    let mut lines = vec!["Account router".to_string()];
    for (provider, accounts) in [("anthropic", anthropic), ("openai", openai)] {
        for account in accounts {
            let name = crate::auth::account_store::masked_account_name(account.email.as_deref());
            let mut parts = vec![format!("{provider} {name}")];
            if let Some(error) = &account.error {
                parts.push(error.clone());
            }
            if let Some(text) = left(account.five_hour_ratio) {
                parts.push(format!(
                    "{} {text}",
                    account.primary_label.as_deref().unwrap_or("5h")
                ));
            }
            if let Some(text) = left(account.seven_day_ratio) {
                parts.push(format!(
                    "{} {text}",
                    account.secondary_label.as_deref().unwrap_or("7d")
                ));
            }
            for window in &account.additional_windows {
                parts.extend(
                    left(Some(window.usage_ratio)).map(|t| format!("{} {t}", window.label)),
                );
            }
            if account.exhausted {
                parts.push("exhausted".into());
            }
            lines.push(parts.join(" · "));
        }
    }
    if lines.len() == 1 {
        lines.push("No OAuth accounts".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod usage_report_tests {
    use super::usage_report;
    use crate::protocol::AccountUsageSnapshot;

    #[test]
    fn usage_report_lists_accounts_with_remaining_quota() {
        let account = AccountUsageSnapshot {
            additional_windows: vec![],
            label: "otter".into(),
            email: Some("jane5@gmail.com".into()),
            exhausted: true,
            primary_label: Some("5h".into()),
            five_hour_ratio: Some(0.0),
            secondary_label: Some("7d".into()),
            five_hour_resets_at: None,
            seven_day_resets_at: None,
            seven_day_ratio: Some(1.0),
            resets_at: None,
            error: None,
            banked_resets: None,
            banked_expires_at: None,
            banked_next_at: None,
        };
        let report = usage_report(&[account], &[]);
        assert_eq!(
            report,
            "Account router\nanthropic j***5@gmail.com · 5h 100% left · 7d 0% left · exhausted"
        );
        assert!(usage_report(&[], &[]).contains("No OAuth accounts"));
    }
}
