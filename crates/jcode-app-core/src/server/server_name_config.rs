// Purpose: Choose configured daemon names and recover registry identity across same-process replacement.
// Invariants: Reuse a socket registration only for this PID and accept name repairs through registry validation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/configured_name.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [runtime]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/initialization.rs
use super::*;

const SERVER_NAME_ENV: &str = "JCODE_SERVER_NAME";
const SERVER_DISPLAY_NAME_ENV: &str = "JCODE_SERVER_DISPLAY_NAME";

pub(super) fn server_identity(
    socket: &std::path::Path,
    cli_name: Option<String>,
) -> ServerIdentity {
    use crate::id::{new_id, new_memorable_server_id, server_icon};

    // Exec keeps the PID and socket; friendly names may belong to another daemon too.
    let previous = crate::registry::find_server_by_socket_sync(socket)
        .filter(|info| info.pid == std::process::id())
        .map(
            |info| match crate::registry::take_server_name_repair(&info) {
                Ok(Some(repaired)) => repaired,
                Ok(None) => info,
                Err(error) => {
                    crate::logging::warn(&format!("Ignoring server name repair: {error}"));
                    info
                }
            },
        );
    let icon = previous.as_ref().map(|info| info.icon.clone());
    let (id, name) = match previous {
        Some(info) => (info.id, info.name),
        None => match configured_server_name(cli_name) {
            Some(name) => (new_id(&format!("server_{name}")), name),
            None => new_memorable_server_id(),
        },
    };
    ServerIdentity {
        icon: icon.unwrap_or_else(|| server_icon(&name).to_string()),
        id,
        name,
        git_hash: jcode_build_meta::git_hash().to_string(),
        version: jcode_build_meta::version().to_string(),
    }
}

pub(super) fn configured_server_name(cli_name: Option<String>) -> Option<String> {
    cli_name
        .as_deref()
        .and_then(normalize_configured_server_name)
        .or_else(configured_server_name_from_env)
}

pub(super) fn configured_server_name_from_env() -> Option<String> {
    [SERVER_NAME_ENV, SERVER_DISPLAY_NAME_ENV]
        .into_iter()
        .find_map(|key| match jcode_env::var(key) {
            Ok(value) => normalize_configured_server_name(&value),
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => {
                crate::logging::warn(&format!(
                    "Ignoring invalid server name environment {key}: {error}"
                ));
                None
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::ScopedEnvVar;

    #[tokio::test]
    #[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
    async fn reload_registration_preserves_identity_with_another_same_named_daemon() {
        let _lock = crate::storage::lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let _home = ScopedEnvVar::set("JCODE_HOME", root.path().join("home"));
        let _runtime = ScopedEnvVar::set("JCODE_RUNTIME_DIR", root.path());
        let _socket = ScopedEnvVar::set("JCODE_SOCKET", root.path().join("jcode.sock"));
        let primary = Server::new_with_name(
            Arc::new(crate::server::tests::StreamingMockProvider::default()),
            Some("garden".into()),
        );
        let primary_info = primary.build_registry_info();
        let mut amq_info = primary_info.clone();
        amq_info.id = "server_garden_amq".into();
        amq_info.socket = root.path().join("amq.sock");
        amq_info.debug_socket = root.path().join("amq-debug.sock");
        let _primary_listener = crate::transport::Listener::bind(&primary_info.socket).unwrap();
        let _amq_listener = crate::transport::Listener::bind(&amq_info.socket).unwrap();
        crate::registry::register_server(primary_info.clone())
            .await
            .unwrap();
        crate::registry::register_server(amq_info.clone())
            .await
            .unwrap();

        let replacement = Server::new(Arc::new(
            crate::server::tests::StreamingMockProvider::default(),
        ));
        assert_eq!(replacement.identity().id, primary_info.id);
        assert_eq!(replacement.identity().name, primary_info.name);
        assert_eq!(replacement.identity().icon, primary_info.icon);
        assert_eq!(
            replacement.build_registry_info().started_at,
            primary_info.started_at
        );
        crate::registry::register_server(replacement.build_registry_info())
            .await
            .unwrap();
        let live = crate::registry::list_servers().await.unwrap();
        assert_eq!(live.len(), 2);
        for info in [primary_info, amq_info] {
            let found = crate::registry::find_server_by_socket_sync(&info.socket).unwrap();
            assert_eq!(found.id, info.id);
        }
    }

    #[cfg(unix)]
    #[test]
    fn same_pid_exec_handoff_applies_validated_name_repair() {
        const PHASE: &str = "JCODE_TEST_IDENTITY_HANDOFF_PHASE";
        const TEST: &str = "server::server_name_config::tests::same_pid_exec_handoff_applies_validated_name_repair";
        let exe = std::env::current_exe().unwrap();
        let phase = jcode_env::var(PHASE).unwrap_or_default();
        if phase.is_empty() {
            let root = tempfile::tempdir().unwrap();
            std::fs::create_dir(root.path().join("tmp")).unwrap();
            let output = jcode_env::command(exe)
                .args(["--exact", TEST, "--nocapture"])
                .env(PHASE, "prepare")
                .env("JCODE_HOME", root.path().join("home"))
                .env("JCODE_RUNTIME_DIR", root.path())
                .env("JCODE_SOCKET", root.path().join("jcode.sock"))
                .env("TMPDIR", root.path().join("tmp"))
                .env("JCODE_TEST_SESSION", "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let _lock = crate::storage::lock_test_env();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let provider = || Arc::new(crate::server::tests::StreamingMockProvider::default());
        if phase == "prepare" {
            let primary = Server::new_with_name(provider(), Some("garden".into()));
            let mut primary_info = primary.build_registry_info();
            primary_info.sessions = vec!["normal-session".into()];
            let mut amq = primary_info.clone();
            amq.id = "server_garden_amq".into();
            amq.socket = super::super::socket_path().with_file_name("amq.sock");
            amq.debug_socket = amq.socket.with_file_name("amq-debug.sock");
            amq.sessions = vec!["amq-session".into()];
            runtime.block_on(async {
                crate::registry::register_server(primary_info.clone())
                    .await
                    .unwrap();
                crate::registry::register_server(amq).await.unwrap();
                crate::registry::stage_server_name_repair(&primary_info, "camp")
                    .await
                    .unwrap();
            });
            let mut command = jcode_env::command(exe);
            command
                .args(["--exact", TEST, "--nocapture"])
                .env(PHASE, "restore");
            panic!(
                "exec failed: {}",
                crate::platform::replace_process(&mut command)
            );
        }
        assert_eq!(phase, "restore");
        let previous =
            crate::registry::find_server_by_socket_sync(&super::super::socket_path()).unwrap();
        let restored = Server::new(provider());
        assert_eq!(restored.identity().id, previous.id);
        assert_eq!(restored.identity().name, "camp");
        assert_eq!(restored.build_registry_info().sessions, previous.sessions);
        assert_eq!(
            restored.build_registry_info().started_at,
            previous.started_at
        );
        runtime
            .block_on(crate::registry::register_server(
                restored.build_registry_info(),
            ))
            .unwrap();
        let registry = runtime
            .block_on(crate::registry::ServerRegistry::load())
            .unwrap();
        assert_eq!(registry.servers.len(), 2);
        assert_eq!(
            registry.servers["camp"].socket,
            super::super::default_socket_path()
        );
        assert_eq!(registry.servers["garden"].id, "server_garden_amq");
        assert!(
            crate::registry::take_server_name_repair(&registry.servers["camp"])
                .unwrap()
                .is_none()
        );
    }
}
