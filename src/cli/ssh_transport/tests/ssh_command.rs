// Purpose: Check SSH arguments, quoting and injection guards.
// Invariants: Commands are inspected and not run.
// Outbound module/file tree:
// src/cli/ssh_transport/tests/ssh_command.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/cloud_managed.rs
// └── src/cli/ssh_transport/tests.rs
use super::*;

#[test]
fn managed_mux_only_borrows_existing_master_and_enables_compression() {
    for managed in [false, true] {
        let mut command = jcode_env::tokio_command("ssh");
        configure_transport(&mut command, managed);
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect();
        for required in [
            "-C",
            "ControlMaster=no",
            "ControlPersist=no",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
        ] {
            assert!(args.contains(&required), "{required}");
        }
        assert_eq!(args.contains(&"-S"), !managed);
        assert!(!args.contains(&"-O"));
    }
}

#[test]
fn rejects_option_and_shell_injection() {
    for host in [
        "",
        "-oProxyCommand=bad",
        "host;echo",
        "user@host@other",
        "$(id)",
        "user name@host",
        "host\nother",
    ] {
        assert!(SshOptions::new(host, "jcode").is_err(), "{host}");
    }
    for host in ["jcode-dev", "user@host", "[::1]", "host.example"] {
        assert!(SshOptions::new(host, "jcode").is_ok(), "{host}");
    }
    for binary in ["", "--help", "jcode\nfalse"] {
        assert!(SshOptions::new("host", binary).is_err());
    }
}

#[test]
fn ephemeral_command_uses_its_own_config_and_pinned_binary() {
    let host = "jcode-ephemeral-cm_0123456789abcdef0123456789abcdef";
    let options = SshOptions::new(host, "/home/ec2-user/bench/jcode").unwrap();
    let command = options.command().unwrap();
    let args: Vec<_> = command
        .as_std()
        .get_args()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let config = args.windows(2).find(|pair| pair[0] == "-F").unwrap();
    assert!(config[1].ends_with("cloud/ephemeral/cm_0123456789abcdef0123456789abcdef/ssh_config"));
    assert_eq!(args[args.len() - 2], host);
    assert!(args.last().unwrap().contains("/home/ec2-user/bench/jcode"));
    assert!(!args.iter().any(|arg| arg == "jcode-cloud"));
}

#[test]
fn managed_command_fails_when_its_private_config_cannot_be_prepared() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    // A file where the private folder belongs.
    std::fs::write(home.path().join("cloud"), "").unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let options = SshOptions::new(crate::cli::cloud_managed::HOST, "jcode").unwrap();
    assert!(options.command().is_err());
}

#[test]
fn command_is_owned_noninteractive_and_quotes_literal_paths() {
    let mut options = SshOptions::new("user@jcode-dev", "/a path/jcode'quoted").unwrap();
    options.daemon_socket = Some("/socket path/native'quoted".into());
    options.working_dir = Some("/workspace with 'quotes'".into());
    let command = options.command().unwrap();
    let args: Vec<_> = command
        .as_std()
        .get_args()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    for required in [
        "-T",
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
        "ControlMaster=no",
        "none",
        "ForkAfterAuthentication=no",
    ] {
        assert!(args.iter().any(|s| s == required), "{required}");
    }
    let remote = args.last().unwrap();
    assert!(remote.contains("exec '/a path/jcode'\\''quoted'"));
    assert!(remote.contains("--socket '/socket path/native'\\''quoted'"));
    assert!(remote.contains("--cwd '/workspace with '\\''quotes'\\'''"));
    assert!(remote.ends_with("server stdio"));
    assert_eq!(args[args.len() - 2], "user@jcode-dev");
}
