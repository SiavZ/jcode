// Purpose: Verify SessionSpawnContext captures local runtime paths and the connected socket in an isolated child test process.
// Invariants: Custom JCODE_HOME and runtime paths are forwarded, defaults resolve to the effective home, and unset optional variables stay absent.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_launch/runtime_context_tests.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn app_core_runtime_allowlist_facade_is_portable() {
    let _: &'static [&'static str] = crate::terminal_launch::RUNTIME_ENV_VARS;
    assert!(crate::terminal_launch::RUNTIME_ENV_VARS.contains(&"JCODE_SOCKET"));
}

fn value<'a>(context: &'a SessionSpawnContext, key: &str) -> Option<&'a str> {
    context
        .runtime_env
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.as_str())
}

fn run_isolated_context_case(mode: &str) -> std::process::Output {
    let parent_home = std::path::PathBuf::from(jcode_env::var_os("HOME").expect("isolated HOME"));

    let root = parent_home.join(format!(
        "jcode-runtime-context-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("create isolated runtime context directory");
    let home = root.join("home with spaces/it's 🧪");
    let runtime_dir = root.join("runtime dir/it's 🧪");
    let xdg_runtime_dir = root.join("xdg runtime/it's 🧪");
    let jcode_home = root.join("jcode home/it's 🧪");
    let api_socket = root.join("api socket.sock");
    let exe = std::env::current_exe().expect("test binary path");
    let mut command = jcode_env::command(exe);
    command
        .args([
            "--exact",
            "session_launch::runtime_context_tests::runtime_context_child",
            "--nocapture",
        ])
        .env_clear()
        .env("HOME", &home)
        .env(
            "XDG_RUNTIME_DIR",
            if mode == "custom" {
                root.join("unused runtime/it's 🧪")
            } else {
                xdg_runtime_dir.clone()
            },
        )
        .env("JCODE_SOCKET", root.join("stale socket.sock"))
        .env("JCODE_CONTEXT_TEST_MODE", mode)
        .env("JCODE_CONTEXT_TEST_HOME", &home)
        .env("JCODE_CONTEXT_TEST_RUNTIME", &runtime_dir)
        .env("JCODE_CONTEXT_TEST_JCODE_HOME", &jcode_home)
        .env("JCODE_CONTEXT_TEST_XDG_RUNTIME", &xdg_runtime_dir)
        .env("JCODE_CONTEXT_TEST_API_SOCKET", &api_socket);
    if mode == "custom" {
        command
            .env("JCODE_HOME", &jcode_home)
            .env("JCODE_RUNTIME_DIR", &runtime_dir);
    } else {
        command
            .env("JCODE_API_SOCKET", &api_socket)
            .env("JCODE_NO_AUTO_UPDATE", "1");
    }
    let output = command.output().expect("run isolated context case");
    std::fs::remove_dir_all(&root).expect("remove isolated runtime context directory");
    output
}

#[cfg(unix)]
#[test]
fn local_runtime_context_captures_custom_paths_and_connected_socket() {
    let output = run_isolated_context_case("custom");
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn local_runtime_context_uses_effective_default_home_and_optional_values() {
    let output = run_isolated_context_case("default");
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn runtime_context_child() {
    let Ok(mode) = jcode_env::var("JCODE_CONTEXT_TEST_MODE") else {
        return;
    };
    let home = jcode_env::var("JCODE_CONTEXT_TEST_HOME").expect("isolated test home");
    let jcode_home = jcode_env::var("JCODE_CONTEXT_TEST_JCODE_HOME").expect("isolated jcode home");
    let runtime_dir = jcode_env::var("JCODE_CONTEXT_TEST_RUNTIME").expect("isolated runtime dir");
    let xdg_runtime_dir =
        jcode_env::var("JCODE_CONTEXT_TEST_XDG_RUNTIME").expect("isolated XDG runtime dir");
    let api_socket = jcode_env::var("JCODE_CONTEXT_TEST_API_SOCKET").expect("isolated API socket");
    let socket = std::path::Path::new(&home).join("connected socket/it's 🧪.sock");
    let context = SessionSpawnContext::default().with_local_runtime(&socket);
    if mode == "custom" {
        assert_eq!(value(&context, "JCODE_HOME"), Some(jcode_home.as_str()));
        assert_eq!(
            value(&context, "JCODE_RUNTIME_DIR"),
            Some(runtime_dir.as_str())
        );

        assert_eq!(value(&context, "JCODE_API_SOCKET"), None);
        assert_eq!(value(&context, "JCODE_NO_AUTO_UPDATE"), None);
    } else {
        let expected_home = std::path::Path::new(&home).join(".jcode");
        assert_eq!(
            value(&context, "JCODE_HOME"),
            Some(expected_home.to_str().unwrap())
        );
        assert_eq!(
            value(&context, "JCODE_RUNTIME_DIR"),
            Some(xdg_runtime_dir.as_str())
        );
        assert_eq!(
            value(&context, "JCODE_API_SOCKET"),
            Some(api_socket.as_str())
        );
        assert_eq!(value(&context, "JCODE_NO_AUTO_UPDATE"), Some("1"));
    }
    assert_eq!(
        value(&context, "JCODE_SOCKET"),
        Some(socket.to_str().unwrap())
    );
    let socket_value = socket.to_string_lossy().into_owned();
    for session_id in ["ses active child", "ses completed child"] {
        let args = resume_args(session_id, None, &context);
        assert_eq!(
            args,
            vec![
                "--fresh-spawn".to_string(),
                "--socket".to_string(),
                socket_value.clone(),
                "--resume".to_string(),
                session_id.to_string(),
            ]
        );
        let command = context.apply(
            crate::terminal_launch::TerminalCommand::new(
                "/usr/local/bin/jcode",
                resume_args(session_id, None, &context),
            )
            .fresh_spawn(),
            "resume",
            session_id,
        );
        assert_eq!(command.session_id.as_deref(), Some(session_id));
        assert_eq!(command.args, args);
        assert_eq!(command.runtime_env, context.runtime_env);
    }
}
