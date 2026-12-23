// Purpose: Check serve, server, SSH attach, ACP and API bridge arguments.
// Invariants: The daemon socket and the API socket stay separate flags.
// Outbound module/file tree:
// src/cli/args/tests/server.rs
// └── src/cli/args/tests.rs
use super::*;

#[test]
fn native_ssh_attach_arguments_parse_and_do_not_steal_local_socket() {
    let args = parse_args([
        "jcode",
        "--ssh",
        "dev",
        "--ssh-binary",
        "/opt/jcode",
        "--ssh-server-socket",
        "/run/native/jcode.sock",
        "--remote-working-dir",
        "/srv/project",
        "self-dev",
    ])
    .unwrap();
    assert_eq!(args.ssh.as_deref(), Some("dev"));
    assert_eq!(args.ssh_binary.as_deref(), Some("/opt/jcode"));
    assert_eq!(
        args.ssh_server_socket.as_deref(),
        Some("/run/native/jcode.sock")
    );
    assert_eq!(args.remote_working_dir.as_deref(), Some("/srv/project"));
    assert!(args.socket.is_none());
    for argv in [
        vec!["jcode", "--ssh", "dev", "--socket", "/local.sock"],
        vec!["jcode", "--ssh-binary", "/opt/jcode"],
        vec!["jcode", "--ssh-server-socket", "/remote.sock"],
    ] {
        assert!(parse_args(argv).is_err());
    }
}

#[cfg(unix)]
#[test]
fn native_server_stdio_preserves_socket_override() {
    let args = parse_args(["jcode", "--socket", "/run/native.sock", "server", "stdio"]).unwrap();
    assert_eq!(args.socket.as_deref(), Some("/run/native.sock"));
    assert!(matches!(
        args.command,
        Some(Command::Server {
            action: ServerCommand::Stdio
        })
    ));
}

#[test]
fn server_start_and_internal_keepalive_parse() {
    let args =
        parse_args(["jcode", "server", "start", "--json"]).expect("server start should parse");
    assert!(matches!(
        args.command,
        Some(Command::Server {
            action: ServerCommand::Start { json: true }
        })
    ));

    let keepalive = parse_args(["jcode", "server", "keepalive"])
        .expect("internal server keepalive should parse");
    assert!(matches!(
        keepalive.command,
        Some(Command::Server {
            action: ServerCommand::Keepalive
        })
    ));
}

#[test]
fn server_promote_parses_default_and_explicit_version() {
    let current = parse_args(["jcode", "server", "promote", "--json"])
        .expect("server promote should default to current");
    assert!(matches!(
        current.command,
        Some(Command::Server {
            action: ServerCommand::Promote {
                version: None,
                json: true,
            }
        })
    ));

    let explicit = parse_args(["jcode", "server", "promote", "abc1234-dirty-deadbeef"])
        .expect("server promote should accept an installed version label");
    assert!(matches!(
        explicit.command,
        Some(Command::Server {
            action: ServerCommand::Promote {
                version: Some(ref version),
                json: false,
            }
        }) if version == "abc1234-dirty-deadbeef"
    ));
}

#[test]
fn serve_server_name_option_parses() {
    let args = parse_args(["jcode", "serve", "--server-name", "mount-cloud/fabian"]).unwrap();
    match args.command {
        Some(Command::Serve { server_name, .. }) => {
            assert_eq!(server_name.as_deref(), Some("mount-cloud/fabian"));
        }
        other => panic!("unexpected command: {:?}", other),
    }
}

#[test]
fn remote_working_dir_option_parses() {
    let args = parse_args([
        "jcode",
        "--socket",
        "/tmp/jcode.sock",
        "--remote-working-dir",
        "/home/agent/project",
    ])
    .unwrap();

    assert_eq!(
        args.remote_working_dir.as_deref(),
        Some("/home/agent/project")
    );
}

#[test]
fn acp_subcommand_parses() {
    let args = parse_args(["jcode", "acp"]).unwrap();
    match args.command {
        Some(Command::Acp) => {}
        other => panic!("unexpected command: {:?}", other),
    }
}

/// The bridge has two sockets and the global `--socket` already owns one of
/// them. When the subcommand flag was also `--socket`, clap bound the global
/// and the bridge listened on, and dialled, the same path: it came up looking
/// healthy and every SDK client got ECONNREFUSED. Keep the names distinct.
#[cfg(unix)]
#[test]
fn api_bridge_socket_flags_do_not_collide() {
    let args = parse_args([
        "jcode",
        "--socket",
        "/tmp/daemon.sock",
        "api-bridge",
        "--api-socket",
        "/tmp/api.sock",
    ])
    .expect("api-bridge should accept both socket flags");
    assert_eq!(args.socket.as_deref(), Some("/tmp/daemon.sock"));
    assert!(matches!(
        args.command,
        Some(Command::ApiBridge { api_socket: Some(ref path), stdio: false, .. }) if path == "/tmp/api.sock"
    ));

    // The bare form must resolve both paths from the environment.
    let bare = parse_args(["jcode", "api-bridge"]).expect("bare api-bridge should parse");
    assert!(matches!(
        bare.command,
        Some(Command::ApiBridge {
            api_socket: None,
            stdio: false,
            ..
        })
    ));

    // `--socket` after the subcommand must not be silently accepted as the
    // API socket, which is the exact confusion this test exists to prevent.
    let ambiguous = parse_args(["jcode", "api-bridge", "--socket", "/tmp/x.sock"]).ok();
    assert!(
        matches!(
            ambiguous.map(|args| (args.socket, args.command)),
            None | Some((
                Some(_),
                Some(Command::ApiBridge {
                    api_socket: None,
                    stdio: false,
                    ..
                })
            ))
        ),
        "`--socket` after api-bridge must bind the daemon socket, never the API socket"
    );
}

#[cfg(unix)]
#[test]
fn api_stdio_accepts_alias_and_daemon_socket_but_not_api_socket() {
    for command in ["api", "api-bridge"] {
        let args = parse_args([
            "jcode",
            "--no-update",
            "--socket",
            "/isolated/daemon.sock",
            command,
            "--stdio",
        ])
        .expect("stdio bridge must accept the API alias and daemon override");
        assert_eq!(args.socket.as_deref(), Some("/isolated/daemon.sock"));
        assert!(args.no_update);
        assert!(matches!(
            args.command,
            Some(Command::ApiBridge {
                api_socket: None,
                stdio: true,
                ..
            })
        ));
        assert!(
            parse_args([
                "jcode",
                command,
                "--stdio",
                "--api-socket",
                "/isolated/api.sock",
            ])
            .is_err(),
            "stdio must not silently ignore an API socket override"
        );
    }
}
