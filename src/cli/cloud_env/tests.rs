// Purpose: Check payload validation, publishing and the callback transport.
// Invariants: Tests restore the environment variables they change.
// Outbound module/file tree:
// src/cli/cloud_env/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/args.rs
// └── src/cli/cloud_env.rs
use super::*;

#[test]
fn rejected_cli_request_returns_redacted_failure() {
    let error = run_cli(super::super::super::args::CloudEnvCommand::Push {
        host: None,
        request: "secret-invalid-request".into(),
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "private environment request rejected");
}

#[test]
#[cfg(unix)]
fn callback_rejects_non_unicode_binary_without_leaking_it() {
    use std::os::unix::ffi::OsStringExt;
    let _lock = storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_SSH_BINARY");
    crate::env::set_var(
        "JCODE_SSH_BINARY",
        std::ffi::OsString::from_vec(b"secret\xff".to_vec()),
    );
    let result = callback_target("test-host".into());
    match previous {
        Some(value) => crate::env::set_var("JCODE_SSH_BINARY", value),
        None => crate::env::remove_var("JCODE_SSH_BINARY"),
    }
    let error = result.expect_err("invalid encoding must fail");
    assert_eq!(error.to_string(), "remote binary encoding invalid");
}

#[test]
#[cfg(unix)]
fn concurrent_workspace_receives_publish_once() {
    let _guard = storage::lock_test_env();
    let temp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let root = temp.path().canonicalize().unwrap();
    struct Home(Option<std::ffi::OsString>);
    impl Drop for Home {
        fn drop(&mut self) {
            match self.0.take() {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _home = Home(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", root.join("private-state"));
    std::fs::create_dir(root.join(".git")).unwrap();
    let barrier = std::sync::Barrier::new(8);
    let statuses = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..8 {
            let root = &root;
            let barrier = &barrier;
            handles.push(scope.spawn(move || {
                let resource = Resource::ProjectFile {
                    path: "shared.env".into(),
                };
                barrier.wait();
                receive(Payload {
                    version: 1,
                    source: Source::LocalPush {},
                    root: root.to_str().unwrap().into(),
                    requirements: vec![resource.clone()],
                    entries: vec![Entry {
                        resource,
                        slot: 0,
                        data: env::encode_bytes(b"test-value"),
                    }],
                })
                .unwrap()
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(statuses.iter().all(|s| s.ok));
    assert_eq!(statuses.iter().map(|s| s.applied).sum::<usize>(), 1);
    assert_eq!(statuses.iter().map(|s| s.skipped).sum::<usize>(), 7);
    assert_eq!(env::load_manifest(&root).unwrap().requirements.len(), 1);
    assert_eq!(
        env::read_private(&root, Path::new("shared.env")).unwrap(),
        b"test-value"
    );
}

#[test]
fn rejects_payload_before_writing() {
    let temp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    let good = Resource::ProjectFile {
        path: "good".into(),
    };
    let bad = Resource::ProjectFile {
        path: "../bad".into(),
    };
    let payload = Payload {
        version: 1,
        source: Source::LocalPush {},
        root: root.to_str().unwrap().into(),
        requirements: vec![good.clone(), bad.clone()],
        entries: vec![
            Entry {
                resource: good,
                slot: 0,
                data: "c2VjcmV0".into(),
            },
            Entry {
                resource: bad,
                slot: 0,
                data: "c2VjcmV0".into(),
            },
        ],
    };
    assert!(receive(payload).is_err());
    assert!(!root.join("good").exists());
    assert!(!root.join(".jcode").exists());
}
#[test]
#[cfg(unix)]
fn rejects_private_key_environment_before_publishing_project_files() {
    let temp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    let file = Resource::ProjectFile {
        path: "allowed".into(),
    };
    let variable = Resource::EnvVar {
        name: "SERVICE_TOKEN".into(),
    };
    let payload = Payload {
        version: 1,
        source: Source::LocalPush {},
        root: root.to_str().unwrap().into(),
        requirements: vec![file.clone(), variable.clone()],
        entries: vec![
            Entry {
                resource: file,
                slot: 0,
                data: env::encode_bytes(b"ordinary content"),
            },
            Entry {
                resource: variable,
                slot: 0,
                data: env::encode_bytes(
                    format!("-----BEGIN {} PRIVATE KEY-----", "OPENSSH").as_bytes(),
                ),
            },
        ],
    };
    assert!(receive(payload).is_err());
    assert!(!root.join("allowed").exists());
    assert!(!root.join(".jcode").exists());
}

#[test]
#[cfg(unix)]
fn bounded_transport_times_out_blocked_pipes_and_descendants() {
    let _lock = storage::lock_test_env();
    for (script, input) in [
        ("sleep 10", vec![0; 1024 * 1024]),
        ("sleep 10 & exit 0", Vec::new()),
    ] {
        let mut command = jcode_env::command("sh");
        command.args(["-c", script]);
        let start = std::time::Instant::now();
        assert!(exchange_bounded(command, input, std::time::Duration::from_millis(100)).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
    }
}
#[test]
#[cfg(unix)]
fn bounded_transport_success() {
    let _lock = storage::lock_test_env();
    let mut command = jcode_env::command("sh");
    command.args(["-c", "cat >/dev/null; printf 'safe-status'"]);
    assert_eq!(
        exchange_bounded(
            command,
            b"opaque-input".to_vec(),
            std::time::Duration::from_secs(3)
        )
        .unwrap(),
        b"safe-status"
    );
}
#[test]
#[cfg(unix)]
fn fulfillment_transport_stays_in_caller_process_group() {
    let _lock = storage::lock_test_env();
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(value) = &self.0 {
                crate::env::set_var("JCODE_CLOUD_ENV_SESSION", value);
            } else {
                crate::env::remove_var("JCODE_CLOUD_ENV_SESSION");
            }
        }
    }
    let _restore = Restore(jcode_env::var_os("JCODE_CLOUD_ENV_SESSION"));
    crate::env::set_var("JCODE_CLOUD_ENV_SESSION", "test-session");
    let mut command = jcode_env::command("sh");
    command.args(["-c", "ps -o pgid= -p $$"]);
    let output = exchange_bounded(command, Vec::new(), std::time::Duration::from_secs(3)).unwrap();
    let group: i32 = std::str::from_utf8(&output)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(group, jcode_sys::getpgrp());
}
#[test]
fn callback_honors_remote_binary() {
    let _lock = storage::lock_test_env();
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(value) = &self.0 {
                crate::env::set_var("JCODE_SSH_BINARY", value);
            } else {
                crate::env::remove_var("JCODE_SSH_BINARY");
            }
        }
    }
    let _restore = Restore(jcode_env::var_os("JCODE_SSH_BINARY"));
    crate::env::set_var("JCODE_SSH_BINARY", "/custom/remote-jcode");
    let target = callback_target("test-host".into()).unwrap();
    assert_eq!(
        target.remote_binary.as_deref(),
        Some("/custom/remote-jcode")
    );
    let command = target
        .remote_command("test-host", &["cloud", "env", "receive"])
        .unwrap();
    assert!(
        command
            .get_args()
            .any(|arg| arg.to_string_lossy().contains("/custom/remote-jcode"))
    );
}
#[test]
fn source_and_request_are_strict() {
    assert!(serde_json::from_str::<Source>(r#"{"kind":"local_push","value":"secret"}"#).is_err());
    assert!(serde_json::from_str::<Source>(r#"{"kind":"arbitrary"}"#).is_err());
    assert!(env::parse_request(br#"{"action":"status","value":"secret"}"#).is_err());
}
#[test]
fn status_never_reflects_errors() {
    let result =
        env::parse_request(br#"{"action":"secret-value"}"#).map(|_| Status::new("available", 0, 0));
    assert!(result.is_err());
    let mut output = Vec::new();
    let error = write_status(result, &mut output).unwrap_err();
    assert_eq!(error.to_string(), "private environment request rejected");
    let output = String::from_utf8(output).unwrap();
    let status: Status = serde_json::from_str(&output).unwrap();
    assert!(!status.ok);
    assert!(!output.contains("secret-value"));
    assert!(output.len() < 128);
}
