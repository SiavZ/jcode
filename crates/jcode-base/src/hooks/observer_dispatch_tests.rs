// Purpose: Check observer fanout, child reaping and client terminal isolation.
// Invariants: Restore process variables and ensure concurrent clients cannot inherit the daemon pane or one another’s identifiers.
// Outbound module/file tree:
// crates/jcode-base/src/hooks/observer_dispatch_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/dispatch.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/hooks_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── external: jcode_env [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[cfg(unix)]
#[test]
fn observer_dispatch_runs_hook_with_event_env() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let record = temp.path().join("event.txt");
    let script = write_executable_script(
        temp.path(),
        "observe.sh",
        &format!(
            "#!/bin/sh\nprintf '%s|%s|%s|%s' \"$JCODE_HOOK_EVENT\" \"$JCODE_HOOK_SESSION_ID\" \"$JCODE_HOOK_STATUS\" \"$JCODE_HOOKS_DISABLED\" > {}\n",
            crate::terminal_launch::sh_escape(&record.to_string_lossy())
        ),
    );

    let prev = jcode_env::var_os("JCODE_HOOK_TURN_END");
    crate::env::set_var("JCODE_HOOK_TURN_END", script.to_string_lossy().to_string());

    dispatch_observer(
        HookEvent::new("turn_end")
            .session_id("ses_obs")
            .field("STATUS", "ok"),
    );

    let mut recorded = String::new();
    for _ in 0..100 {
        if let Ok(data) = std::fs::read_to_string(&record)
            && !data.is_empty()
        {
            recorded = data;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    match prev {
        Some(value) => crate::env::set_var("JCODE_HOOK_TURN_END", value),
        None => crate::env::remove_var("JCODE_HOOK_TURN_END"),
    }
    assert_eq!(recorded, "turn_end|ses_obs|ok|1");
}

#[cfg(target_os = "linux")]
#[test]
fn observer_dispatch_reaps_completed_hook() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let record = temp.path().join("pid.txt");
    let script = write_executable_script(
        temp.path(),
        "record-pid.sh",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$$\" > {}\n",
            crate::terminal_launch::sh_escape(&record.to_string_lossy())
        ),
    );

    let previous = jcode_env::var_os("JCODE_HOOK_TURN_END");
    crate::env::set_var("JCODE_HOOK_TURN_END", script.to_string_lossy().to_string());
    dispatch_observer(HookEvent::new("turn_end").session_id("ses_reap"));

    let mut pid: Option<u32> = None;
    for _ in 0..100 {
        pid = std::fs::read_to_string(&record)
            .ok()
            .and_then(|value| value.strip_suffix('\n').and_then(|pid| pid.parse().ok()));
        if pid.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOOK_TURN_END", value),
        None => crate::env::remove_var("JCODE_HOOK_TURN_END"),
    }

    let pid = pid.expect("hook should record its pid");
    let process = std::path::PathBuf::from(format!("/proc/{pid}"));
    for _ in 0..100 {
        if !process.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("completed hook process {pid} was not reaped");
}

#[cfg(unix)]
#[test]
fn observer_dispatch_runs_each_configured_command() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let first_record = temp.path().join("first.txt");
    let second_record = temp.path().join("second.txt");
    let first = write_executable_script(
        temp.path(),
        "first.sh",
        &format!(
            "#!/bin/sh\nprintf first > {}\n",
            crate::terminal_launch::sh_escape(&first_record.to_string_lossy())
        ),
    );
    let second = write_executable_script(
        temp.path(),
        "second.sh",
        &format!(
            "#!/bin/sh\nprintf second > {}\n",
            crate::terminal_launch::sh_escape(&second_record.to_string_lossy())
        ),
    );
    let previous = jcode_env::var_os("JCODE_HOOK_SESSION_START");
    crate::env::set_var(
        "JCODE_HOOK_SESSION_START",
        format!(
            "[{:?}, {:?}]",
            first.to_string_lossy(),
            second.to_string_lossy()
        ),
    );

    dispatch_observer(HookEvent::new("session_start").session_id("ses_multi"));
    for _ in 0..100 {
        // The shell creates the file before `printf` fills it.
        let filled = |path| std::fs::metadata(path).is_ok_and(|file| file.len() > 0);
        if filled(&first_record) && filled(&second_record) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOOK_SESSION_START", value),
        None => crate::env::remove_var("JCODE_HOOK_SESSION_START"),
    }
    assert_eq!(std::fs::read_to_string(first_record).unwrap(), "first");
    assert_eq!(std::fs::read_to_string(second_record).unwrap(), "second");
}

#[tokio::test]
async fn concurrent_client_terminal_environments_remain_isolated() {
    async fn pane_id(env: Vec<(String, String)>) -> Option<String> {
        with_client_terminal_env(env, async {
            let event = HookEvent::new("session_start");
            let command = build_hook_process("hook", &event).unwrap();
            command.get_envs().find_map(|(key, value)| {
                (key == "HERDR_PANE_ID")
                    .then(|| value.map(|value| value.to_string_lossy().into_owned()))
                    .flatten()
            })
        })
        .await
    }

    let (left, right) = tokio::join!(
        pane_id(vec![("HERDR_PANE_ID".to_string(), "pane-left".to_string())]),
        pane_id(vec![(
            "HERDR_PANE_ID".to_string(),
            "pane-right".to_string()
        )]),
    );
    assert_eq!(left.as_deref(), Some("pane-left"));
    assert_eq!(right.as_deref(), Some("pane-right"));
}

#[cfg(unix)]
#[tokio::test]
async fn hook_process_replaces_daemon_terminal_env_with_client_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let script = write_executable_script(
        temp.path(),
        "env.sh",
        "#!/bin/sh\nprintf '%s|%s|%s|%s' \"$TMUX_PANE\" \"$HERDR_PANE_ID\" \"$JCODE_CLIENT_TMUX_PANE\" \"$JCODE_CLIENT_HERDR_PANE_ID\"\n",
    );
    let previous_tmux = jcode_env::var_os("TMUX_PANE");
    let previous_herdr = jcode_env::var_os("HERDR_PANE_ID");
    crate::env::set_var("TMUX_PANE", "daemon-pane");
    crate::env::set_var("HERDR_PANE_ID", "daemon-herdr");

    let run_for_pane = |tmux: &'static str, herdr: &'static str| {
        let script = script.clone();
        with_client_terminal_env(
            vec![
                ("TMUX_PANE".to_string(), tmux.to_string()),
                ("HERDR_PANE_ID".to_string(), herdr.to_string()),
            ],
            async move {
                tokio::task::yield_now().await;
                build_hook_process(&script.to_string_lossy(), &HookEvent::new("turn_start"))
                    .expect("hook command")
                    .output()
                    .expect("run hook")
            },
        )
    };
    let (first_output, second_output) = tokio::join!(
        run_for_pane("client-pane-a", "herdr-pane-a"),
        run_for_pane("client-pane-b", "herdr-pane-b")
    );

    match previous_tmux {
        Some(value) => crate::env::set_var("TMUX_PANE", value),
        None => crate::env::remove_var("TMUX_PANE"),
    }
    match previous_herdr {
        Some(value) => crate::env::set_var("HERDR_PANE_ID", value),
        None => crate::env::remove_var("HERDR_PANE_ID"),
    }
    assert!(first_output.status.success());
    assert!(second_output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&first_output.stdout),
        "client-pane-a|herdr-pane-a|client-pane-a|herdr-pane-a"
    );
    assert_eq!(
        String::from_utf8_lossy(&second_output.stdout),
        "client-pane-b|herdr-pane-b|client-pane-b|herdr-pane-b"
    );
}

#[tokio::test]
async fn the_current_clients_terminal_var_is_read_only_inside_its_scope() {
    assert_eq!(current_client_terminal_var("YARAN_SESSION_ID"), None);
    let env = vec![("YARAN_SESSION_ID".to_string(), "agent-7".to_string())];
    let seen = with_client_terminal_env(env, async {
        (
            current_client_terminal_var("YARAN_SESSION_ID"),
            current_client_terminal_var("AM_ME"),
        )
    })
    .await;
    assert_eq!(seen, (Some("agent-7".to_string()), None));
}
