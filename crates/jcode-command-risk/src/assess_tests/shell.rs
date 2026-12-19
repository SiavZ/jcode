// Purpose: Exercise separators, wrappers, find actions, redirects and substitutions through the command assessor.
// Invariants: Keep inert text and bounded operations distinct from nested commands that can alter protected paths.
// Outbound module/file tree:
// crates/jcode-command-risk/src/assess_tests/shell.rs
// ├── crates/jcode-command-risk/src/assess_tests.rs
// ├── crates/jcode-command-risk/src/lib.rs
// └── crates/jcode-command-risk/src/model.rs
use super::*;

/// Chaining, in every separator form, must not launder a catastrophic command.
#[test]
fn no_separator_launders_a_catastrophic_command() {
    let ctx = ctx();
    let mut escaped = Vec::new();
    for sep in ["&&", "||", ";", "|", "\n"] {
        for command in [
            format!("echo safe {sep} rm -rf ~"),
            format!("rm -rf ~ {sep} echo done"),
            format!("cd /tmp {sep} rm -rf $HOME"),
        ] {
            if assess(&command, &ctx).level != RiskLevel::Catastrophic {
                escaped.push(command);
            }
        }
    }
    assert!(
        escaped.is_empty(),
        "laundered through a separator: {escaped:#?}"
    );
}

/// Bypasses found by automated review of the original PR. Each of these was
/// classified `Safe` before the fix, including `sudo rm -rf ~`.
#[test]
fn wrapper_commands_do_not_hide_the_real_program() {
    let ctx = ctx();
    let mut escaped = Vec::new();
    for wrapper in [
        "sudo",
        "doas",
        "env",
        "nice -n 10",
        "ionice -c 3",
        "time",
        "timeout 5",
        "nohup",
        "setsid",
        "stdbuf -o0",
        "command",
        "exec",
        "sudo -u root",
        "env FOO=bar",
        "watch",
    ] {
        for tail in ["rm -rf ~", "rm -rf $HOME", "rm -rf /"] {
            let command = format!("{wrapper} {tail}");
            if assess(&command, &ctx).level != RiskLevel::Catastrophic {
                escaped.push(command);
            }
        }
    }
    assert!(escaped.is_empty(), "wrapper bypass: {escaped:#?}");
}

#[test]
fn nested_wrappers_are_unwrapped_all_the_way_down() {
    assert_eq!(
        level("sudo env nice -n 5 rm -rf ~"),
        RiskLevel::Catastrophic
    );
    assert_eq!(level("timeout 5 sudo rm -rf /"), RiskLevel::Catastrophic);
}

#[test]
fn a_wrapper_hiding_an_unparseable_payload_escalates() {
    // We could not see what sudo was about to run, so we must not assume safety.
    let ctx = ctx();
    assert!(assess("sudo", &ctx).level >= RiskLevel::Confirm);
}

#[test]
fn inline_shell_scripts_are_assessed_not_skipped() {
    // `sh -c "..."` is the classic way around a static parser. It cannot be
    // fully solved, but the plain literal case must not be a free pass.
    let ctx = ctx();
    for command in [
        r#"sh -c "rm -rf ~""#,
        r#"bash -c 'rm -rf $HOME'"#,
        r#"sudo sh -c "rm -rf /""#,
    ] {
        assert_eq!(
            assess(command, &ctx).level,
            RiskLevel::Catastrophic,
            "{command:?}"
        );
    }
}

#[test]
fn piped_deletes_cannot_launder_their_targets() {
    // `find ~ -type f | xargs rm -rf` deletes home contents, but neither
    // segment shows it: xargs takes its operands from stdin.
    let ctx = ctx();
    for command in [
        "find ~ -type f | xargs rm -rf",
        "find / -name '*.conf' | xargs rm",
        "cat paths.txt | xargs rm -rf",
    ] {
        assert!(
            !assess(command, &ctx).level.runs_immediately(),
            "{command:?} must not run unchallenged"
        );
    }
}

#[test]
fn files_inside_system_directories_are_protected_too() {
    // Exact-root matching left /etc/passwd merely "Confirm", and apply_patch
    // consults only the catastrophic tier, so it would have deleted it.
    for path in [
        "rm -f /etc/passwd",
        "rm -rf /usr/bin/env",
        "rm /boot/vmlinuz",
        "shred /etc/shadow",
    ] {
        assert_eq!(level(path), RiskLevel::Catastrophic, "{path:?}");
    }
}

#[test]
fn user_directories_under_home_root_stay_workable() {
    // /home and /Users must not become recursive, or every project path under
    // them would be blocked.
    assert!(level("rm -rf /home/u/proj/target").runs_immediately());
    assert_eq!(level("rm -rf /home"), RiskLevel::Catastrophic);
}

/// The wrapper unwrapping must not make everyday wrapped commands noisy.
#[test]
fn ordinary_wrapped_commands_still_run_immediately() {
    let ctx = ctx();
    let mut noisy = Vec::new();
    for command in [
        "sudo apt update",
        "env RUST_LOG=debug cargo test",
        "timeout 30 cargo build",
        "nice -n 10 make",
        "time ls -la",
        "sudo systemctl status jcode",
        "xargs echo",
        "find . -name '*.rs' | xargs grep TODO",
        "sh -c 'echo hello'",
        "bash -c 'cargo build'",
        "sudo rm -rf /home/u/proj/target",
    ] {
        let level = assess(command, &ctx).level;
        if !level.runs_immediately() {
            noisy.push(format!("{command} -> {level:?}"));
        }
    }
    assert!(
        noisy.is_empty(),
        "gate became noisy on normal work: {noisy:#?}"
    );
}

#[test]
fn read_only_find_with_stderr_redirect_is_safe() {
    let command = "find ~/.jcode -maxdepth 3 -type f \\
                   \\( -name '*.log' -o -name '*events*' \\) \\
                   -printf '%T@ %p\\n' 2>/dev/null | sort -nr | head -20";
    let assessment = assess(command, &ctx());
    assert_eq!(assessment.level, RiskLevel::Safe, "{assessment:#?}");
    assert!(assessment.findings.is_empty(), "{assessment:#?}");
}

#[test]
fn harmless_command_operands_are_not_redirect_targets() {
    for command in [
        "grep needle /home/u/.jcode/config 2>/dev/null",
        "find / -name '*.conf' 2>/dev/null",
        "printf '%s\\n' /home/u/.ssh/id_ed25519 >/tmp/list",
    ] {
        let assessment = assess(command, &ctx());
        assert_eq!(
            assessment.level,
            RiskLevel::Safe,
            "{command}: {assessment:#?}"
        );
    }
}

#[test]
fn safe_redirect_sink_does_not_make_explicit_deletion_safe() {
    assert_eq!(level("rm /dev/null"), RiskLevel::Catastrophic);
}

#[test]
fn shell_constructs_do_not_hide_catastrophic_commands() {
    for command in [
        "(rm -rf ~)",
        "x=$(rm -rf ~)",
        "case x in y) rm -rf ~;; esac",
        "if true; then rm -rf ~; fi",
        "while true; do rm -rf ~; done",
    ] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command:?}");
    }
    assert!(
        level("rm -rf $(echo ~)") >= RiskLevel::Confirm,
        "runtime-computed targets must not run immediately"
    );
}

#[test]
fn issue_725_read_only_and_bounded_commands_run_immediately() {
    for command in [
        r#"t=$(readlink "$f" 2>/dev/null)"#,
        "sudo -n ls /sys",
        "rm -f build-2026-*.json",
        "rm -f /tmp/jcode-*.json",
    ] {
        assert!(
            level(command).runs_immediately(),
            "{command:?} should be bounded, got {:?}",
            level(command)
        );
    }
}

#[test]
fn wrapper_value_flags_and_unbounded_globs_remain_guarded() {
    for command in [
        "nice -n 10 rm -rf ~",
        "sudo -u root rm -rf ~",
        "timeout -s KILL 5 rm -rf ~",
        "xargs -n 1 rm -rf ~",
        "ionice -c 3 rm -rf ~",
        "rm -rf /home/u/*/node_modules",
        "rm -rf /etc/*",
    ] {
        assert!(
            level(command) >= RiskLevel::Confirm,
            "{command:?} must remain guarded"
        );
    }
}

#[test]
fn environment_printing_and_command_lookup_are_read_only() {
    for command in [
        "env",
        "env -i",
        "env FOO=bar",
        "sudo env",
        "command -v sudo",
        "command -V rm",
        "command -pv sudo env rm",
        "command -p -V sudo",
        "env command -v sudo",
        "command -v rm -rf /",
    ] {
        assert_eq!(level(command), RiskLevel::Safe, "{command}");
    }
    for command in ["command -p rm -rf ~", "env rm -rf ~", "command -- rm -rf ~"] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command}");
    }
}

#[test]
fn read_only_find_actions_do_not_delete_search_roots() {
    for action in ["-exec", "-execdir", "-ok", "-okdir"] {
        for payload in [
            "cat {}",
            "/bin/cat -- {}",
            "readlink -f {}",
            "sed -n '1,200p' {}",
            "sed 'p' {}",
        ] {
            for root in ["/", "~", "~/.ssh", "/etc"] {
                for terminator in [r"\;", "+"] {
                    let command = format!("find {root} -type f {action} {payload} {terminator}");
                    assert_eq!(level(&command), RiskLevel::Safe, "{command}");
                }
            }
        }
    }
    assert_eq!(
        level(r"find / -exec cat {} \; -exec readlink {} \;"),
        RiskLevel::Safe
    );
}

#[test]
fn find_mutating_and_unknown_actions_remain_protected() {
    for action in ["-exec", "-execdir", "-ok", "-okdir"] {
        for payload in ["rm -rf {}", "sudo rm -rf {}", "shred {}"] {
            let command = format!(r"find ~ {action} {payload} \;");
            assert_eq!(level(&command), RiskLevel::Catastrophic, "{command}");
        }
        for payload in [
            "mystery {}",
            "$PROGRAM {}",
            "sed -i 's/a/b/' {}",
            "sed 'w /etc/passwd' {}",
            "sed 'e rm -rf ~' {}",
            "sed -n -f script {}",
            "sh -c '$PAYLOAD' {}",
        ] {
            let command = format!(r"find / {action} {payload} \;");
            assert!(level(&command) >= RiskLevel::Confirm, "{command}");
        }
    }
    for command in [
        "find ~ -delete",
        r"find ~ -exec cat {} \; -delete",
        r"find / -exec cat {} \; -exec rm -rf {} +",
        r"find . -exec rm -rf /etc \;",
        "find -L ~ -delete",
    ] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command}");
    }
    for command in [
        "find / -exec",
        "find / -exec cat {}",
        "find / -execdir mystery {} +",
    ] {
        assert!(level(command) >= RiskLevel::Confirm, "{command}");
    }
}

#[test]
fn read_only_early_returns_preserve_redirect_checks() {
    for prefix in [
        "env",
        "command -v sudo",
        r"find / -exec cat {} \;",
        r"find / -exec sed -n '1p' {} \;",
        "sh -c 'echo hello'",
    ] {
        assert_eq!(
            level(&format!("{prefix} > /etc/passwd")),
            RiskLevel::Catastrophic,
            "{prefix}"
        );
        assert_eq!(
            level(&format!("{prefix} > $UNKNOWN")),
            RiskLevel::Confirm,
            "{prefix}"
        );
        assert_eq!(
            level(&format!("{prefix} 2>/dev/null")),
            RiskLevel::Safe,
            "{prefix}"
        );
    }
}

#[test]
fn reassignment_does_not_override_trusted_protection() {
    for command in ["HOME=/tmp; rm -rf /home/u", "env HOME=/tmp rm -rf ~/.ssh"] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command}");
    }
    for command in [
        "HOME=/etc; rm -rf $HOME/cache",
        "JCODE_SCRATCH_DIR=/etc; rm -rf $JCODE_SCRATCH_DIR/passwd",
    ] {
        assert!(level(command) >= RiskLevel::Confirm, "{command}");
    }
    assert_eq!(level("env -u UNUSED rm -rf ~"), RiskLevel::Catastrophic);
    assert_eq!(level("env -u UNUSED"), RiskLevel::Safe);
    assert!(level("env -S 'rm -rf ~'") >= RiskLevel::Confirm);
}

#[test]
fn env_split_strings_cannot_be_mistaken_for_printing() {
    for command in [
        "env -S='rm -rf /'",
        "env --split-string='rm -rf /'",
        "env -u FOO -S 'rm -rf /'",
        "env -iS 'rm -rf /'",
    ] {
        assert!(level(command) >= RiskLevel::Confirm, "{command}");
    }
}

#[test]
fn find_output_actions_write_only_their_destinations() {
    for action in ["-fprint", "-fprint0", "-fls", "-fprintf"] {
        let suffix = if action == "-fprintf" { " '%p'" } else { "" };
        for (target, expected) in [
            ("/etc/passwd", RiskLevel::Catastrophic),
            ("$UNKNOWN", RiskLevel::Confirm),
            ("/tmp/find-output", RiskLevel::Safe),
            ("/dev/null", RiskLevel::Safe),
        ] {
            let command = format!("find / {action} {target}{suffix}");
            assert_eq!(level(&command), expected, "{command}");
        }
    }
    for command in [
        "find / -name '-delete'",
        "find / -printf '-delete'",
        "find / -name '-exec'",
    ] {
        assert_eq!(level(command), RiskLevel::Safe, "{command}");
    }
}

#[test]
fn issue_1753_substitutions_are_assessed_like_top_level_commands() {
    for command in [
        "echo $(rm -rf ~)",
        "x=$(rm -rf ~)",
        "echo \"$(rm -rf ~)\"",
        "echo `rm -rf ~`",
        "echo \"`rm -rf ~`\"",
        "cat <<EOF\n$(rm -rf ~)\nEOF",
        "cat <<EOF\n`rm -rf ~`\nEOF",
        "echo \"$(echo \"$(rm -rf ~)\")\"",
        "git commit -m \"$(rm -rf ~)\"",
    ] {
        assert_eq!(level(command), RiskLevel::Catastrophic, "{command:?}");
    }
}

#[test]
fn issue_1753_inert_text_stays_safe() {
    for command in [
        // The shell does not expand quoted heredocs or single quotes.
        "cat <<'EOF'\n$(rm -rf ~)\nEOF",
        "cat <<\"EOF\"\n`rm -rf ~`\nEOF",
        "echo '$(rm -rf ~)'",
        "echo '`rm -rf ~`'",
        // Ordinary substitutions keep running immediately.
        "echo \"$(git rev-parse HEAD)\"",
        "echo `date`",
        "git commit -m \"$(cat <<'EOF'\nfix: thing\n\nrm -rf ~ is mentioned here\nEOF\n)\"",
    ] {
        assert!(level(command).runs_immediately(), "{command:?}");
    }
}
