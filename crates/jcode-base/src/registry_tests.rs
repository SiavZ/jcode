// Purpose: Exercise colliding IDs and names, socket lookup, stale cleanup and repair validation.
// Invariants: Protect live sockets and session routing and verify rejected repairs leave registrations unchanged.
// Outbound module/file tree:
// crates/jcode-base/src/registry_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::storage::lock_test_env;
#[cfg(unix)]
use crate::transport::Listener;
use std::ffi::OsString;

fn test_server_info(name: &str) -> ServerInfo {
    ServerInfo {
        id: format!("server_{}_123", name),
        name: name.to_string(),
        icon: "🔥".to_string(),
        socket: PathBuf::from(format!("/tmp/{}.sock", name)),
        debug_socket: PathBuf::from(format!("/tmp/{}-debug.sock", name)),
        git_hash: "abc1234".to_string(),
        version: "v0.1.123".to_string(),
        pid: std::process::id(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        sessions: Vec::new(),
    }
}

#[test]
fn test_server_info_display_name() {
    let info = test_server_info("blazing");
    assert_eq!(info.display_name(), "🔥 blazing");
}

#[test]
fn test_registry_find_by_name() {
    let mut registry = ServerRegistry::default();
    let info = test_server_info("blazing");
    registry.register(info);

    assert!(registry.find_by_name("blazing").is_some());
    assert!(registry.find_by_name("frozen").is_none());
}

#[test]
fn registry_registration_preserves_ids_when_names_match_other_ids() {
    let mut first = test_server_info("id-b");
    first.id = "id-a".into();
    let mut second = test_server_info("other");
    second.id = "id-b".into();
    let mut third = test_server_info("other");
    third.id = "id-c".into();
    third.socket = PathBuf::from("/test/third.sock");
    for entries in [
        vec![first.clone(), second.clone()],
        vec![second.clone(), first.clone()],
        vec![first.clone(), second.clone(), third.clone()],
        vec![third.clone(), second.clone(), first.clone()],
    ] {
        let mut registry = ServerRegistry::default();
        for entry in &entries {
            registry.register(entry.clone());
        }
        assert_eq!(registry.servers.len(), entries.len());
        for entry in &entries {
            assert_eq!(
                registry.find_by_name(&entry.id).unwrap().socket,
                entry.socket
            );
        }
        assert_eq!(registry.find_by_name("other").is_none(), entries.len() == 3);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn same_name_registration_preserves_live_socket_and_session_routing() {
    let _guard = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());

    let mut primary = test_server_info("garden");
    primary.id = "server_garden_primary".into();
    primary.socket = home.path().join("jcode.sock");
    primary.debug_socket = home.path().join("jcode-debug.sock");
    primary.sessions = vec!["normal-session".into()];
    let mut amq = primary.clone();
    amq.id = "server_garden_amq".into();
    amq.socket = home.path().join("amq.sock");
    amq.debug_socket = home.path().join("amq-debug.sock");
    amq.sessions = vec!["amq-session".into()];
    let _primary_listener = Listener::bind(&primary.socket).unwrap();
    let _amq_listener = Listener::bind(&amq.socket).unwrap();

    // Keep an old name-keyed snapshot readable, then race two real publishers.
    let mut legacy = ServerRegistry::default();
    legacy.servers.insert(primary.name.clone(), primary.clone());
    legacy.save().await.unwrap();
    let (first, second) = tokio::join!(
        register_server(primary.clone()),
        register_server(amq.clone()),
    );
    first.unwrap();
    second.unwrap();
    let live = list_servers().await.unwrap();
    let found_primary = find_server_by_socket_sync(&primary.socket);
    let found_amq = find_server_by_socket_sync(&amq.socket);
    let mut registry = ServerRegistry::load().await.unwrap();
    assert!(registry.find_by_name("garden").is_none());
    assert_eq!(
        registry.find_by_name(&primary.id).unwrap().socket,
        primary.socket
    );
    assert_eq!(registry.find_by_name(&amq.id).unwrap().socket, amq.socket);
    // The old unregister implementation must not delete either collision.
    assert!(registry.servers.remove("garden").is_none());
    primary.git_hash = "reloaded".into();
    register_server(primary.clone()).await.unwrap();
    let reloaded = list_servers().await.unwrap();
    assert!(stage_server_name_repair(&primary, "garden").await.is_err());
    let mut stale = primary.clone();
    stale.id.push_str("-stale");
    assert!(stage_server_name_repair(&stale, "camp").await.is_err());
    stale = primary.clone();
    stale.pid = primary.pid + 1;
    assert!(stage_server_name_repair(&stale, "camp").await.is_err());
    stale = primary.clone();
    stale.socket = home.path().join("wrong.sock");
    assert!(stage_server_name_repair(&stale, "camp").await.is_err());
    let unchanged = serde_json::to_value(ServerRegistry::load().await.unwrap()).unwrap();
    for field in ["id", "pid", "socket"] {
        stage_server_name_repair(&primary, "camp").await.unwrap();
        let path = name_repair_path(&primary.socket).unwrap();
        let mut tampered: ServerInfo =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        match field {
            "id" => tampered.id.push_str("-stale"),
            "pid" => tampered.pid += 1,
            "socket" => tampered.socket = home.path().join("wrong.sock"),
            _ => unreachable!(),
        }
        crate::storage::write_json_secret(&path, &tampered).unwrap();
        assert!(
            take_server_name_repair(&primary).is_err(),
            "reject changed {field}"
        );
        assert_eq!(
            serde_json::to_value(ServerRegistry::load().await.unwrap()).unwrap(),
            unchanged
        );
    }
    stage_server_name_repair(&primary, "camp").await.unwrap();
    let mut occupied = amq.clone();
    occupied.id = "server_camp_occupied".into();
    occupied.name = "camp".into();
    occupied.socket = home.path().join("camp.sock");
    occupied.debug_socket = home.path().join("camp-debug.sock");
    let _occupied_listener = Listener::bind(&occupied.socket).unwrap();
    register_server(occupied.clone()).await.unwrap();
    let occupied_snapshot = serde_json::to_value(ServerRegistry::load().await.unwrap()).unwrap();
    assert!(take_server_name_repair(&primary).is_err());
    assert_eq!(
        serde_json::to_value(ServerRegistry::load().await.unwrap()).unwrap(),
        occupied_snapshot
    );
    unregister_server(&occupied.id).await.unwrap();
    assert_eq!(
        serde_json::to_value(ServerRegistry::load().await.unwrap()).unwrap(),
        unchanged
    );
    stage_server_name_repair(&primary, "camp").await.unwrap();
    let repaired = take_server_name_repair(&primary).unwrap().unwrap();
    assert!(take_server_name_repair(&primary).unwrap().is_none());
    assert_eq!(repaired.id, primary.id);
    assert_eq!(repaired.sessions, primary.sessions);
    register_server(repaired).await.unwrap();
    let repaired_registry = ServerRegistry::load().await.unwrap();
    assert_eq!(
        repaired_registry.find_by_name("camp").unwrap().socket,
        primary.socket
    );
    assert_eq!(
        repaired_registry.find_by_name("garden").unwrap().socket,
        amq.socket
    );
    assert!(repaired_registry.servers.contains_key("camp"));
    assert!(repaired_registry.servers.contains_key("garden"));
    unregister_server(&primary.id).await.unwrap();
    let survivor = list_servers().await.unwrap();
    let survivor_registry = ServerRegistry::load().await.unwrap();

    if let Some(previous) = previous {
        crate::env::set_var("JCODE_HOME", previous);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    assert_eq!(
        live.len(),
        2,
        "friendly names must not replace another daemon"
    );
    let found_primary = found_primary.unwrap();
    assert_eq!(reloaded.len(), 2, "reload must update only its own daemon");
    assert_eq!(survivor.len(), 1);
    assert_eq!(survivor[0].id, amq.id);
    assert_eq!(survivor_registry.find_by_name("garden").unwrap().id, amq.id);
    assert_eq!(found_primary.id, primary.id);
    assert_eq!(found_primary.sessions, primary.sessions);
    let found_amq = found_amq.unwrap();
    assert_eq!(found_amq.id, amq.id);
    assert_eq!(found_amq.sessions, amq.sessions);
}

#[test]
fn find_server_by_socket_sync_returns_matching_server() {
    let _guard = lock_test_env();
    let temp_home = tempfile::tempdir().expect("temp home");
    let prev_home: Option<OsString> = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let socket = PathBuf::from("/tmp/blazing.sock");
    let mut registry = ServerRegistry::default();
    let mut info = test_server_info("blazing");
    info.socket = socket.clone();
    registry.register(info.clone());
    std::fs::create_dir_all(temp_home.path()).expect("create temp home");
    std::fs::write(
        registry_path().expect("registry path"),
        serde_json::to_string(&registry).expect("serialize registry"),
    )
    .expect("write registry");

    let found = find_server_by_socket_sync(&socket).expect("find server by socket");
    assert_eq!(found.name, info.name);
    assert_eq!(found.icon, info.icon);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cleanup_stale_preserves_live_socket_paths() {
    let _guard = lock_test_env();
    let temp_home = tempfile::tempdir().expect("temp home");
    let prev_home: Option<OsString> = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let temp_runtime = tempfile::tempdir().expect("temp runtime");
    let socket = temp_runtime.path().join("jcode.sock");
    let debug_socket = temp_runtime.path().join("jcode-debug.sock");
    let _listener = Listener::bind(&socket).expect("bind live socket");
    let _debug_listener = Listener::bind(&debug_socket).expect("bind live debug socket");
    let dead_pid = {
        let mut child = jcode_env::command("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn short-lived child");
        let pid = child.id();
        let _ = child.wait().expect("wait for short-lived child");
        pid
    };

    let mut registry = ServerRegistry::default();
    registry.register(ServerInfo {
        id: "server_old_1".to_string(),
        name: "old".to_string(),
        icon: "🪦".to_string(),
        socket: socket.clone(),
        debug_socket: debug_socket.clone(),
        git_hash: "deadbeef".to_string(),
        version: "v0.0.0".to_string(),
        pid: dead_pid,
        started_at: "2026-01-01T00:00:00Z".to_string(),
        sessions: Vec::new(),
    });

    registry.save().await.expect("save stale registry");
    let removed = registry.cleanup_stale().await.expect("cleanup stale");
    assert_eq!(removed, vec!["old".to_string()]);
    assert!(
        socket.exists(),
        "cleanup_stale must not unlink a live server socket path"
    );
    assert!(
        debug_socket.exists(),
        "cleanup_stale must not unlink a live debug socket path"
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
