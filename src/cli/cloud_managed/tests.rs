// Purpose: Check API errors, SSH config, host keys and the generated script.
// Invariants: No test contacts the machine API.
// Outbound module/file tree:
// src/cli/cloud_managed/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: clap [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/args.rs
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_managed/connect.rs
// ├── src/cli/cloud_managed/control_api.rs
// ├── src/cli/cloud_managed/host_prepare.rs
// ├── src/cli/cloud_managed/proxy.rs
// ├── src/cli/cloud_managed/ssh_config.rs
// └── src/cli/cloud_move.rs
use super::DEFAULT_API_BASE;
use super::control_api::{Reply, api_client, describe_error};
use super::host_prepare::prepare_script_for_paths;
#[cfg(unix)]
use super::proxy::ssh_parent_watch;
use super::proxy::validated_host_keys;
use super::ssh_config::{
    control_namespace, dir, key_path, known_hosts_path, managed_ssh_config, prepare_ssh,
    proxy_executable, ssh_config_path, ssh_quote,
};
use std::path::PathBuf;

#[test]
fn account_errors_name_the_next_step() {
    use crate::subscription_catalog as catalog;
    let expired = describe_error(401, "unauthorized", "revoked");
    assert!(expired.starts_with(catalog::CLOUD_SIGN_IN_EXPIRED));
    assert!(expired.contains("`jcode account login`"));
    let unpaid = describe_error(402, "cloud_not_entitled", "");
    assert!(unpaid.starts_with(catalog::CLOUD_NOT_ENTITLED));
    assert!(unpaid.contains(catalog::JCODE_PRICING_URL));
    let signed_out = catalog::cloud_account_required_message();
    assert!(signed_out.starts_with(catalog::CLOUD_ACCOUNT_REQUIRED));
    assert!(signed_out.contains("`jcode account login`"));
    assert_eq!(describe_error(409, "busy", "try later"), "try later");
}

#[test]
fn an_api_address_without_https_is_refused_instead_of_replaced() {
    use super::control_api::account;
    let _lock = crate::storage::lock_test_env();
    let _key = jcode_env::EnvVarGuard::set("JCODE_API_KEY", "offline-test-account");
    let base = jcode_env::EnvVarGuard::set("JCODE_API_BASE", "http://127.0.0.1:9/v1");
    let error = account().err().expect("http must be refused");
    assert!(error.to_string().contains("JCODE_API_BASE"), "{error:#}");
    drop(base);
    let _base = jcode_env::EnvVarGuard::set("JCODE_API_BASE", "https://127.0.0.1:9/v1/");
    assert_eq!(account().unwrap().base, "https://127.0.0.1:9/v1");
}

#[test]
fn api_client_is_built_once_per_process() {
    // A client per poll re-read the system certificate store every
    // POLL_INTERVAL for as long as a proxy waited.
    let first = api_client().unwrap();
    let second = api_client().unwrap();
    assert!(std::ptr::eq(first, second));
}

#[test]
fn only_a_lost_connection_after_the_first_reply_keeps_polling() {
    use super::connect::keep_polling;
    use anyhow::Context;
    let unreachable = || {
        Err::<Reply, _>(api_client().unwrap().get("not a url").build().unwrap_err())
            .context("could not reach Jcode Cloud")
    };
    assert!(keep_polling(unreachable(), false).is_err());
    let reply = keep_polling(unreachable(), true).unwrap();
    assert!(!reply.ready);
    assert!(reply.message.unwrap().contains("could not reach"));
    assert!(keep_polling(Err(anyhow::anyhow!("not entitled")), true).is_err());
}

#[cfg(unix)]
#[test]
fn ssh_parent_watch_is_quiet_while_the_parent_lives() {
    let abandoned = ssh_parent_watch();
    assert!(!abandoned());
}

#[test]
fn prepare_ssh_cli_is_hidden_and_only_prepares_local_files() {
    use super::super::args::{CloudCommand, CloudMachineAction};
    use clap::ValueEnum;

    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("https://{}/v1", listener.local_addr().unwrap());
    struct RestoreEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            for (name, value) in &self.0 {
                match value {
                    Some(value) => crate::env::set_var(name, value),
                    None => crate::env::remove_var(name),
                }
            }
        }
    }
    let _restore = RestoreEnv(
        ["JCODE_HOME", "JCODE_API_KEY", "JCODE_API_BASE"]
            .into_iter()
            .map(|name| (name, jcode_env::var_os(name)))
            .collect(),
    );
    crate::env::set_var("JCODE_HOME", home.path());
    crate::env::set_var("JCODE_API_KEY", "offline-test-account");
    crate::env::set_var("JCODE_API_BASE", &base);

    let args = crate::cli::args::parse_args([
        "jcode",
        "--no-update",
        "--no-selfdev",
        "cloud",
        "machine",
        "prepare-ssh",
    ])
    .unwrap();
    assert!(matches!(
        args.command,
        Some(super::super::args::Command::Cloud(CloudCommand::Machine {
            action: CloudMachineAction::PrepareSsh
        }))
    ));
    assert!(
        CloudMachineAction::PrepareSsh
            .to_possible_value()
            .unwrap()
            .is_hide_set()
    );

    super::super::cloud_move::run_cli(CloudCommand::Machine {
        action: CloudMachineAction::PrepareSsh,
    })
    .unwrap();
    let config = ssh_config_path().unwrap();
    let original_key = std::fs::read(key_path().unwrap()).unwrap();
    assert!(key_path().unwrap().with_extension("pub").is_file());
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("cloud proxy")
    );
    assert!(!known_hosts_path().unwrap().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, mode) in [
            (dir().unwrap(), 0o700),
            (config.clone(), 0o600),
            (key_path().unwrap(), 0o600),
        ] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                mode
            );
        }
    }
    std::fs::write(&config, "stale config").unwrap();
    prepare_ssh().unwrap();
    assert!(
        std::fs::read_to_string(config)
            .unwrap()
            .contains("Host jcode-cloud")
    );
    assert_eq!(std::fs::read(key_path().unwrap()).unwrap(), original_key);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn several_threads_can_write_the_same_private_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ssh_config");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..50 {
                    super::write_private(&path, "config").unwrap();
                }
            });
        }
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "config");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn proxy_executable_survives_replaced_binary() {
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("jcode");
    std::fs::write(&live, b"x").unwrap();
    assert_eq!(proxy_executable(live.clone()), live);
    // Updated in place: kernel reports "(deleted)" but the path has a new file.
    let deleted = PathBuf::from(format!("{} (deleted)", live.display()));
    assert_eq!(proxy_executable(deleted), live);
    // Gone entirely: never return the deleted marker path.
    let gone = PathBuf::from(format!("{} (deleted)", dir.path().join("old").display()));
    assert!(
        !proxy_executable(gone)
            .to_string_lossy()
            .ends_with("(deleted)")
    );
}

#[test]
fn host_keys_reject_injection() {
    let reply = Reply {
        host_keys: vec![
            "ssh-ed25519 AAAAC3Nza".into(),
            "ssh-rsa AAAA".into(),
            "ssh-ed25519 AAAA\n* ssh-ed25519 BBBB".into(),
        ],
        ..Default::default()
    };
    assert_eq!(
        validated_host_keys(&reply).unwrap(),
        vec!["ssh-ed25519 AAAAC3Nza"]
    );
    assert!(validated_host_keys(&Reply::default()).is_err());
}

#[test]
fn prepare_script_targets_release_and_home() {
    let script = prepare_script_for_paths(
        "/home/me",
        Some("v0.99.123"),
        "/opt/jcode-cloud/jcode",
        true,
    );
    assert!(script.contains("want='v0.99.123'"));
    assert!(script.contains("'/home/me'"));
    assert!(script.contains("cloud receive --help"));
}

#[test]
fn managed_config_multiplexes_in_private_directory() {
    let dir = std::path::Path::new("/home/test user/100%/cloud");
    let config = managed_ssh_config(
        dir,
        &dir.join("id_ed25519"),
        &dir.join("known_hosts"),
        std::path::Path::new("/opt/jcode"),
        Some("0123456789abcdef"),
    );
    assert!(config.contains("  ControlMaster auto\n"));
    assert!(config.contains("  ControlPath \"/home/test user/100%%/cloud/0123456789abcdef-%C\"\n"));
    assert!(config.contains("  ControlPersist 60\n"));
    assert!(config.contains("  StrictHostKeyChecking yes\n"));
    assert!(config.contains("  IdentityAgent none\n"));
}

#[test]
fn control_namespace_is_account_and_endpoint_scoped() {
    let namespace = control_namespace("secret-a", DEFAULT_API_BASE).unwrap();
    assert_eq!(namespace.len(), 16);
    assert!(namespace.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        Some(namespace.clone()),
        control_namespace(" secret-a ", DEFAULT_API_BASE)
    );
    assert_ne!(
        Some(namespace.clone()),
        control_namespace("secret-b", DEFAULT_API_BASE)
    );
    assert_ne!(
        Some(namespace),
        control_namespace("secret-a", "https://other.example/v1")
    );
    assert_eq!(control_namespace("  ", DEFAULT_API_BASE), None);
}

#[test]
fn managed_config_disables_multiplexing_without_account() {
    let path = std::path::Path::new("/private/cloud");
    let config = managed_ssh_config(path, path, path, path, None);
    assert!(config.contains("  ControlMaster no\n"));
    assert!(config.contains("  ControlPath none\n"));
    assert!(config.contains("  ControlPersist no\n"));
    assert!(!config.contains("%C"));
}

#[test]
fn ssh_quote_wraps_spaces() {
    assert_eq!(ssh_quote("/a/b"), "/a/b");
    assert_eq!(ssh_quote("/a b/c"), "\"/a b/c\"");
}
