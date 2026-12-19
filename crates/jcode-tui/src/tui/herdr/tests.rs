// Purpose: Check environment activation, report arguments, sequencing and resume fallback.
// Invariants: Use a serialized fake executable and retry without resume only for usage errors.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/herdr/tests.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/herdr.rs
// └── external: sh [test]
use super::*;

fn env(pairs: &[(&str, &str)]) -> Option<HerdrEnv> {
    let map: std::collections::HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    HerdrEnv::from_lookup(|key| map.get(key).cloned())
}

#[test]
fn activates_only_inside_herdr_with_all_vars() {
    let full = [
        ("HERDR_ENV", "1"),
        ("HERDR_PANE_ID", "p1"),
        ("HERDR_BIN_PATH", "/usr/bin/herdr"),
        ("HERDR_SOCKET_PATH", "/tmp/herdr.sock"),
    ];
    assert_eq!(
        env(&full),
        Some(HerdrEnv {
            bin: "/usr/bin/herdr".into(),
            pane_id: "p1".into()
        })
    );
    assert_eq!(env(&[]), None);
    let mut not_one = full;
    not_one[0] = ("HERDR_ENV", "0");
    assert_eq!(env(&not_one), None);
    for skip in 1..full.len() {
        let partial: Vec<_> = full
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, kv)| *kv)
            .collect();
        assert_eq!(env(&partial), None, "missing {}", full[skip].0);
    }
}

#[test]
fn report_args_include_resume_command_after_separator() {
    let report = StateReport {
        state: AgentState::Idle,
        session_id: Some("session_fox_123".into()),
        resume_argv: resume_argv_for_session("session_fox_123", |_| None),
    };
    assert_eq!(
        report_args("p1", &report, 42),
        [
            "pane",
            "report-agent",
            "p1",
            "--source",
            "jcode",
            "--agent",
            "jcode",
            "--state",
            "idle",
            "--seq",
            "42",
            "--agent-session-id",
            "session_fox_123",
            "--",
            "jcode",
            "--resume",
            "session_fox_123"
        ]
    );
}

#[test]
fn report_args_without_session_omit_resume() {
    let report = StateReport {
        state: AgentState::Working,
        session_id: None,
        resume_argv: None,
    };
    let args = report_args("p1", &report, 7);
    assert_eq!(&args[7..], ["--state", "working", "--seq", "7"]);
}

#[test]
fn release_args_match_herdr_cli() {
    assert_eq!(
        release_args("p1", 9),
        [
            "pane",
            "release-agent",
            "p1",
            "--source",
            "jcode",
            "--agent",
            "jcode",
            "--seq",
            "9"
        ]
    );
}

#[test]
fn resume_argv_validation_follows_herdr_rules() {
    let ok = |v: &[&str]| valid_resume_argv(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert!(ok(&["jcode", "--resume", "session_a"]));
    assert!(!ok(&[]));
    assert!(!ok(&["/usr/bin/jcode"]));
    assert!(!ok(&["jcode", "it's"]));
    assert!(!ok(&["jcode", "a\nb"]));
    assert!(!ok(&vec!["x"; 65]));
    assert!(!ok(&["jcode", &"x".repeat(9000)]));
    assert_eq!(resume_argv_for_session("bad'id", |_| None), None);
}

#[test]
fn resume_argv_keeps_ssh_target_and_selfdev() {
    let vars: std::collections::HashMap<&str, &str> = [
        ("JCODE_SSH_REMOTE", "devbox"),
        ("JCODE_SSH_WORKING_DIR", "/srv/repo"),
        (jcode_selfdev_types::CLIENT_SELFDEV_ENV, "1"),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        resume_argv_for_session("session_a", |k| vars.get(k).map(|v| v.to_string())).unwrap(),
        [
            "jcode",
            "--ssh",
            "devbox",
            "--remote-working-dir",
            "/srv/repo",
            "--resume",
            "session_a",
            "self-dev"
        ]
    );
}

#[test]
fn seq_is_strictly_increasing() {
    let a = next_seq();
    let b = next_seq();
    let c = next_seq();
    assert!(a < b && b < c);
}

/// Fake herdr for `send_report` tests. Each call is logged; any call
/// carrying the `--` resume separator exits with `resume_exit_code`.
/// Holds the test lock and resets [`RESUME_UNSUPPORTED`] on drop, so a
/// failing assertion cannot leak the global flag into other tests.
#[cfg(unix)]
struct FakeHerdr {
    dir: std::path::PathBuf,
    env: HerdrEnv,
    _serial: std::sync::MutexGuard<'static, ()>,
}

#[cfg(unix)]
impl FakeHerdr {
    fn new(resume_exit_code: i32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        static SERIAL: Mutex<()> = Mutex::new(());
        let serial = lock(&SERIAL);
        RESUME_UNSUPPORTED.store(false, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "jcode-herdr-fake-{}-{}",
            std::process::id(),
            next_seq()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("herdr");
        // The script logs next to itself via `$0` rather than embedding
        // the temp path, so any `TMPDIR` (spaces, quotes) works.
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/calls.log\"\nfor a in \"$@\"; do [ \"$a\" = -- ] && exit {resume_exit_code}; done\nexit 0\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = HerdrEnv {
            bin: bin.display().to_string(),
            pane_id: "p1".into(),
        };
        Self {
            dir,
            env,
            _serial: serial,
        }
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(unix)]
impl Drop for FakeHerdr {
    fn drop(&mut self) {
        RESUME_UNSUPPORTED.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn idle_report_with_resume() -> StateReport {
    StateReport {
        state: AgentState::Idle,
        session_id: Some("session_fox_1".into()),
        resume_argv: resume_argv_for_session("session_fox_1", |_| None),
    }
}

#[cfg(unix)]
#[test]
fn report_falls_back_to_state_only_when_herdr_rejects_resume() {
    // herdr < 0.9.2 treats the `--` resume separator as a usage error.
    let herdr = FakeHerdr::new(USAGE_ERROR_EXIT_CODE);
    send_report(&herdr.env, idle_report_with_resume());
    assert!(RESUME_UNSUPPORTED.load(Ordering::Relaxed));
    send_report(&herdr.env, idle_report_with_resume());

    let calls = herdr.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[0].contains(" -- jcode --resume session_fox_1"));
    assert!(!calls[1].contains(" -- "));
    assert!(calls[1].contains("--agent-session-id session_fox_1"));
    // Remembered: later reports skip the doomed first attempt.
    assert!(!calls[2].contains(" -- "));
}

#[cfg(unix)]
#[test]
fn report_keeps_resume_after_non_usage_failure() {
    // A transient failure (not a usage error) must not disable resume.
    let herdr = FakeHerdr::new(1);
    send_report(&herdr.env, idle_report_with_resume());
    assert!(!RESUME_UNSUPPORTED.load(Ordering::Relaxed));

    let calls = herdr.calls();
    assert_eq!(calls.len(), 1, "no state-only retry expected: {calls:?}");
    assert!(calls[0].contains(" -- jcode --resume session_fox_1"));
}
