// Purpose: Verify SSH argument handling, handshake deadlines, child reaping and disconnect diagnostics.
// Invariants: Synthetic child commands stand in for remote hosts. Only the last client clone closes its transport.
// Outbound module/file tree:
// crates/jcode-sdk/src/ssh/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-sdk/src/ssh/options.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use crate::{
    JcodeClient,
    api::{API_VERSION_MAJOR, ApiEvent, ServerFrame},
};
use std::time::Instant;

fn fake(script: &str) -> (SshTransport, u32) {
    let mut command = jcode_env::command("/bin/sh");
    command.env_clear().args(["-c", script]);
    let transport = SshTransport::spawn_command(command).unwrap();
    let pid = transport
        .process
        .child
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .id();
    (transport, pid)
}

fn options() -> SshConnectOptions {
    SshConnectOptions {
        connect_timeout: Duration::from_millis(150),
        request_timeout: None,
        ..SshConnectOptions::new("fake-host")
    }
}

fn assert_reaped(pid: u32) {
    let error = jcode_sys::waitpid_nohang(pid as i32).expect_err("SSH child was not reaped");
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
}

fn hello() -> String {
    serde_json::to_string(&ServerFrame::reply(
        1,
        ApiEvent::HelloOk {
            version: API_VERSION_MAJOR,
            server: "fake-ssh".into(),
            capabilities: vec![],
        },
    ))
    .unwrap()
}

#[test]
fn rejects_hosts_that_can_inject_options_or_shell_commands() {
    for host in [
        "",
        "-oProxyCommand=evil",
        "host name",
        "host;touch x",
        "$(evil)",
        "x`evil`",
        "x\ny",
        "ssh://host",
        "a@b@c",
        "-user@host",
    ] {
        assert!(
            SshConnectOptions::new(host).command().is_err(),
            "accepted {host:?}"
        );
    }
    for host in [
        "desktop",
        "user@host.example",
        "127.0.0.1",
        "[::1]",
        "fe80::1%eth0",
    ] {
        assert!(
            SshConnectOptions::new(host).command().is_ok(),
            "rejected {host}"
        );
    }
    let mut opts = options();
    opts.user = Some("root;evil".into());
    assert!(opts.command().is_err());
    opts.user = None;
    opts.port = Some(0);
    assert!(opts.command().is_err());
    opts.port = None;
    opts.connect_timeout = Duration::ZERO;
    assert!(opts.command().is_err());
    opts.connect_timeout = Duration::from_secs(2);
    opts.client_name = "\0".repeat(1024);
    assert!(opts.command().is_err());
}

#[test]
fn managed_hosts_use_only_the_supplied_identity_and_pinned_host_keys() {
    let mut opts = options();
    opts.host = "203.0.113.7".into();
    opts.user = Some("ec2-user".into());
    opts.identity_file = Some("/run/jcode/key".into());
    opts.known_hosts_file = Some("/run/jcode/known_hosts".into());
    opts.isolated_config = true;
    let command = opts.command().unwrap();
    let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
    assert!(args.windows(2).any(|a| a == ["-F", "/dev/null"]));
    for expected in [
        "IdentityFile=/run/jcode/key",
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "UserKnownHostsFile=/run/jcode/known_hosts",
        "GlobalKnownHostsFile=/dev/null",
        "StrictHostKeyChecking=yes",
        "BatchMode=yes",
    ] {
        assert!(args.contains(&expected), "missing {expected}: {args:?}");
    }
    for bad in ["relative/key", "/tmp/%h", "/tmp/a\nb"] {
        let mut opts = opts.clone();
        opts.identity_file = Some(bad.into());
        assert!(opts.command().is_err(), "accepted identity {bad:?}");
        let mut opts = opts.clone();
        opts.identity_file = None;
        opts.known_hosts_file = Some(bad.into());
        assert!(opts.command().is_err(), "accepted known_hosts {bad:?}");
    }
}

#[test]
fn preserves_system_ssh_configuration_without_weakening_host_verification() {
    let mut opts = options();
    opts.port = Some(2222);
    opts.user = Some("alice".into());
    opts.remote_binary = "/opt/a b/jcode'$(false)".into();
    let command = opts.command().unwrap();
    let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(command.get_program(), "ssh");
    assert!(args.contains(&"StrictHostKeyChecking=yes"));
    assert!(args.contains(&"BatchMode=yes"));
    assert!(!args.contains(&"-F"));
    assert!(!args.iter().any(|arg| arg.contains("KnownHostsFile")));
    assert!(args.windows(2).any(|a| a == ["-p", "2222"]));
    assert!(args.windows(2).any(|a| a == ["-l", "alice"]));
    assert_eq!(args[args.len() - 2], "fake-host");
    assert!(args.last().unwrap().ends_with(" --no-update api --stdio"));
    let quoted = shell_quote(&opts.remote_binary);
    let output = jcode_env::command("/bin/sh")
        .args(["-c", &format!("printf '%s' {quoted}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        opts.remote_binary
    );
}

#[test]
fn handshake_timeout_is_bounded_even_without_request_timeout_and_reaps_child() {
    let (transport, pid) = fake("echo 'waiting for remote jcode' >&2; exec /bin/sleep 30");
    let start = Instant::now();
    let error = JcodeClient::over_ssh(transport, options()).err().unwrap();
    assert_eq!(error.kind, ErrorKind::StartupTimeout);
    assert!(error.message.contains("waiting for remote jcode"));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_reaped(pid);
}

#[test]
fn ssh_stderr_is_reported_and_failed_child_is_reaped() {
    let (transport, pid) = fake("echo 'Permission denied (publickey)' >&2; exit 255");
    let error = JcodeClient::over_ssh(transport, options()).err().unwrap();
    assert!(
        error.message.contains("Permission denied (publickey)"),
        "{error}"
    );
    assert!(error.message.contains("api --stdio"));
    assert_reaped(pid);
}

#[test]
fn final_clone_drop_kills_and_reaps_but_earlier_clone_drop_does_not() {
    // Request IDs are odd (hello = 1, ping = 3). Even IDs are notifications.
    let pong = serde_json::to_string(&ServerFrame::reply(3, ApiEvent::Pong)).unwrap();
    let script = format!(
        "read -r hello; printf '%s\\n' {}; read -r ping; printf '%s\\n' {}; exec /bin/sleep 30",
        shell_quote(&hello()),
        shell_quote(&pong)
    );
    let (transport, pid) = fake(&script);
    let mut opts = options();
    opts.request_timeout = Some(Duration::from_secs(2));
    let client = JcodeClient::over_ssh(transport, opts).unwrap();
    assert!(client.socket_path().as_os_str().is_empty());
    let clone = client.clone();
    drop(client);
    clone.ping().unwrap();
    let start = Instant::now();
    drop(clone);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_reaped(pid);
}

#[test]
fn malformed_handshake_closes_owned_ssh_process() {
    let (transport, pid) = fake("read -r hello; echo 'not JSON'; exec /bin/sleep 30");
    assert!(JcodeClient::over_ssh(transport, options()).is_err());
    assert_reaped(pid);
}

#[test]
fn dropping_unconnected_transport_reaps_ssh() {
    let (transport, pid) = fake("exec /bin/sleep 30");
    drop(transport);
    assert_reaped(pid);
}

#[test]
fn startup_watchdog_interrupts_a_blocked_hello_write() {
    let (transport, pid) = fake("exec /bin/sleep 30");
    let mut opts = options();
    // Bypass public validation to exercise the process watchdog, rather
    // than depending on a platform's pipe capacity for startup safety.
    opts.client_name = "x".repeat(1024 * 1024);
    let start = Instant::now();
    let error = JcodeClient::over_ssh(transport, opts).err().unwrap();
    assert_eq!(error.kind, ErrorKind::StartupTimeout);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_reaped(pid);
}

#[test]
fn established_disconnect_fails_requests_with_ssh_stderr_and_reaps() {
    let script = format!(
        "read -r hello; printf '%s\\n' {}; read -r ping; echo 'remote channel failed' >&2; exit 17",
        shell_quote(&hello())
    );
    let (transport, pid) = fake(&script);
    let client = JcodeClient::over_ssh(transport, options()).unwrap();
    let error = client.ping().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Disconnected);
    assert!(error.message.contains("remote channel failed"), "{error}");
    assert!(client.is_closed());
    assert_reaped(pid);
}

#[test]
fn streaming_disconnect_preserves_ssh_stderr() {
    let script = format!(
        "read -r hello; printf '%s\\n' {}; read -r message; echo 'stream channel failed' >&2; exit 17",
        shell_quote(&hello())
    );
    let (transport, pid) = fake(&script);
    let client = JcodeClient::over_ssh(transport, options()).unwrap();
    let error = client
        .run("fake-session", "test", crate::RunOptions::default())
        .unwrap_err();
    assert!(error.message.contains("stream channel failed"), "{error}");
    assert_reaped(pid);
}

#[test]
fn stderr_is_bounded_and_drained_without_backpressure() {
    let script = "i=0; while [ $i -lt 5000 ]; do echo 'a fairly long SSH diagnostic line' >&2; i=$((i+1)); done; echo FINAL_DIAGNOSTIC >&2; exit 255";
    let (transport, pid) = fake(script);
    let mut opts = options();
    opts.connect_timeout = Duration::from_secs(5);
    let error = JcodeClient::over_ssh(transport, opts).err().unwrap();
    assert!(error.message.contains("FINAL_DIAGNOSTIC"));
    assert!(error.message.len() < STDERR_LIMIT + 1024);
    assert_reaped(pid);
}
