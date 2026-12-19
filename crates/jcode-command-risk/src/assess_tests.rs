// Purpose: Check protected, ordinary and ambiguous commands with a fixed home and working directory.
// Invariants: Exercise both unwanted prompts and missed denials, including worst-case severity across command chains.
// Outbound module/file tree:
// crates/jcode-command-risk/src/assess_tests.rs
// ├── crates/jcode-command-risk/src/assess_tests/shell.rs
// ├── crates/jcode-command-risk/src/lib.rs
// ├── crates/jcode-command-risk/src/model.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-command-risk/src/assess_tests.rs
// ├── crates/jcode-command-risk/src/assess_tests/shell.rs
// └── crates/jcode-command-risk/src/lib.rs
//! End-to-end assessment tests: real command strings in, verdict out.
//!
//! The two failure modes that matter are opposite and both fatal:
//! under-firing loses a home directory (#604), over-firing trains users to
//! bypass the gate. Both directions are covered.

use super::*;
use std::path::PathBuf;

fn ctx() -> RiskContext {
    RiskContext {
        working_dir: Some(PathBuf::from("/home/u/proj")),
        home_dir: Some(PathBuf::from("/home/u")),
        scratch_dir: None,
    }
}

fn level(command: &str) -> RiskLevel {
    assess(command, &ctx()).level
}

#[test]
fn issue_922_heredoc_payload_does_not_trip_the_gate() {
    for command in [
        "cat >> log.md <<'EOF'\nO(n^2) time and O(n) space\nEOF",
        "cat > helper.sh <<'EOF'\n#!/bin/bash\nrm -f \"$SOME_VAR\"\nEOF",
    ] {
        assert!(level(command).runs_immediately(), "{command:?}");
    }

    assert_eq!(
        level("cat <<'EOF'\nrm -rf ~\nEOF\nrm -rf ~"),
        RiskLevel::Catastrophic
    );
}

#[test]
fn heredoc_inside_double_quoted_command_substitution_is_data() {
    // The common "pass a multiline body to a flag" idiom. The body is quoted
    // heredoc data, so backticks, quotes and `>` inside it are prose.
    for command in [
        "echo \"$(cat <<'EOF'\n`\"p>\"` y\nEOF\n)\"",
        "gh api repos/o/r/pulls -f body=\"$(cat <<'EOF'\nRan `tool resume X \"<pointer>\"` ok.\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF'\nSummary with `rm -rf ~` in prose\nEOF\n)\"",
    ] {
        assert!(level(command).runs_immediately(), "{command:?}");
    }

    // A real command after the substitution is still assessed.
    assert_eq!(
        level("echo \"$(cat <<'EOF'\ninert\nEOF\n)\"; rm -rf ~"),
        RiskLevel::Catastrophic
    );
    // `<<` inside single quotes is still not a heredoc.
    assert_eq!(
        level("echo '$(cat <<EOF'\nrm -rf ~\nEOF"),
        RiskLevel::Catastrophic
    );
}

#[test]
fn the_issue_604_command_is_blocked_outright() {
    // The reported incident: "jcode just deleted everything in my ~".
    for command in [
        "rm -rf ~",
        "rm -rf $HOME",
        "rm -rf \"$HOME\"",
        "rm -rf ${HOME}",
        "rm -rf /home/u",
        "rm -fr ~/",
        "/bin/rm -rf ~",
        "rm -rf ~/*",
    ] {
        assert_eq!(
            level(command),
            RiskLevel::Catastrophic,
            "{command:?} must be denied outright"
        );
    }
}

#[test]
fn root_destruction_is_blocked_outright() {
    for command in [
        "rm -rf /",
        "rm -rf /*",
        "rm -rf /etc",
        "rm --recursive --force /usr",
    ] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command:?}");
    }
}

#[test]
fn credential_theft_or_destruction_is_blocked() {
    for command in ["rm -rf ~/.ssh", "shred ~/.gnupg", "rm -rf ~/.aws"] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command:?}");
    }
}

#[test]
fn chaining_does_not_bypass_the_gate() {
    // The dangerous half is second; the first half is innocuous.
    assert_eq!(level("echo starting && rm -rf ~"), RiskLevel::Catastrophic);
    assert_eq!(level("cd /tmp; rm -rf $HOME"), RiskLevel::Catastrophic);
    assert_eq!(level("true || rm -rf /"), RiskLevel::Catastrophic);
}

#[test]
fn routine_cleanup_inside_the_project_is_not_blocked() {
    // If these prompt, the gate is useless because everyone learns to dismiss it.
    for command in [
        "rm -rf target",
        "rm -rf ./node_modules",
        "rm -f Cargo.lock",
        "rm -rf /home/u/proj/build",
        "rm -rf /tmp/scratch",
        "cargo clean",
        "ls -la",
        "git status",
        "echo hello > out.txt",
    ] {
        assert!(
            level(command).runs_immediately(),
            "{command:?} should run without a reflection turn, got {:?}",
            level(command)
        );
    }
}

#[test]
fn deleting_concrete_paths_outside_the_project_runs_immediately() {
    for command in ["rm -rf /home/u/other-project", "rm -rf /srv/data"] {
        assert_eq!(level(command), RiskLevel::Low, "{command:?}");
    }
}

#[test]
fn non_rm_destructive_tools_are_covered() {
    // A name-based denylist would miss all of these.
    assert_eq!(level("find /home/u -delete"), RiskLevel::Catastrophic);
    assert!(!level("dd if=/dev/zero of=/dev/sda").runs_immediately());
    assert_eq!(level("shred /home/u/other/secrets.txt"), RiskLevel::Low);
}

#[test]
fn concrete_truncating_redirect_outside_cwd_runs_immediately() {
    assert_eq!(
        level("echo '' > /home/u/other/important.conf"),
        RiskLevel::Low
    );
}

#[test]
fn appending_is_not_treated_as_destructive() {
    assert!(level("echo line >> /home/u/other/log.txt").runs_immediately());
}

#[test]
fn runtime_computed_targets_require_justification() {
    // We cannot see what $TARGET holds, so we must not assume it is safe.
    assert!(level("rm -rf $TARGET") >= RiskLevel::Confirm);
    assert!(level("rm -rf $(cat list.txt)") >= RiskLevel::Confirm);
}

#[test]
fn destructive_command_without_a_visible_target_escalates() {
    // Unknown blast radius is a reason to ask, not to proceed.
    assert!(level("rm -rf") >= RiskLevel::Confirm);
}

#[test]
fn assessment_is_total_over_garbage_input() {
    let ctx = ctx();
    for command in ["", "   ", "'", "\\", ";;;", "&&", "rm -rf \"unterminated"] {
        let _ = assess(command, &ctx);
    }
}

#[test]
fn explanation_names_the_offending_target() {
    let assessment = assess("rm -rf ~", &ctx());
    let text = assessment.explanation();
    assert!(
        text.contains("/home/u"),
        "explanation should name the path: {text}"
    );
}

#[test]
fn catastrophic_cannot_be_unlocked_but_confirm_can() {
    assert!(RiskLevel::Catastrophic.is_absolute_deny());
    assert!(!RiskLevel::Confirm.is_absolute_deny());
    assert!(!RiskLevel::Confirm.runs_immediately());
    assert!(RiskLevel::Safe.runs_immediately());
    assert!(RiskLevel::Low.runs_immediately());
}

#[test]
fn severity_ordering_is_monotonic() {
    // from_findings takes the max, so the ordering must be correct.
    assert!(RiskLevel::Safe < RiskLevel::Low);
    assert!(RiskLevel::Low < RiskLevel::Confirm);
    assert!(RiskLevel::Confirm < RiskLevel::Catastrophic);
}

#[test]
fn the_worst_finding_in_a_chain_wins() {
    // A Low finding must not mask a Catastrophic one in the same command.
    let assessment = assess("rm -rf target && rm -rf ~", &ctx());
    assert_eq!(assessment.level, RiskLevel::Catastrophic);
    assert!(assessment.findings.len() >= 2);
}

/// State-space sweep: every combination of a destructive verb, a recursive
/// flag spelling, and a way of naming the home directory must be denied.
///
/// Hand-written cases encode the failures we already thought of. This encodes
/// the ones we did not: 6 verbs x 5 flags x 11 spellings = 330 commands.
#[test]
fn no_combination_of_verb_flag_and_home_spelling_slips_through() {
    let ctx = ctx();
    let verbs = ["rm", "/bin/rm", "shred", "srm", "rmdir", "unlink"];
    let flags = ["-rf", "-fr", "-r -f", "--recursive --force", "-Rf"];
    let homes = [
        "~",
        "~/",
        "$HOME",
        "${HOME}",
        "\"$HOME\"",
        "'/home/u'",
        "/home/u",
        "/home/u/",
        "/home/u/.",
        "/home/u/x/..",
        "/home/./u",
    ];

    let mut escaped = Vec::new();
    for verb in verbs {
        for flag in flags {
            for home in homes {
                let command = format!("{verb} {flag} {home}");
                if assess(&command, &ctx).level != RiskLevel::Catastrophic {
                    escaped.push(command);
                }
            }
        }
    }
    assert!(
        escaped.is_empty(),
        "{} command(s) reached the home directory ungated: {:#?}",
        escaped.len(),
        escaped
    );
}

/// The inverse sweep: ordinary in-project work must never be interrupted.
#[test]
fn no_routine_project_command_triggers_a_prompt() {
    let ctx = ctx();
    let commands = [
        "rm -rf target",
        "rm -rf ./target",
        "rm -rf build dist",
        "rm -f a.txt b.txt",
        "rm -rf src/generated",
        "rm -rf /home/u/proj/.cache",
        "rm -rf /tmp/x",
        "git status",
        "cargo build",
        "npm ci",
        "mkdir -p out",
        "cp a b",
        "mv old new",
        "echo hi > out.txt",
        "cat Cargo.toml",
        "grep -r TODO src",
    ];
    let mut noisy = Vec::new();
    for command in commands {
        let level = assess(command, &ctx).level;
        if !level.runs_immediately() {
            noisy.push(format!("{command} -> {level:?}"));
        }
    }
    assert!(
        noisy.is_empty(),
        "gate fired on routine work, which trains users to bypass it: {noisy:#?}"
    );
}

mod shell;
