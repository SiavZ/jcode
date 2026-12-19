// Purpose: Verify client environment replacement, detection priority and multiplexer commands.
// Invariants: Serialize environment mutations and check that pane arguments and metadata use the requesting client.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_client_env_vars.rs
// ├── crates/jcode-terminal-launch/src/lib_spawn_command.rs
// ├── crates/jcode-terminal-launch/src/lib_tests.rs
// └── external: std [test]
use super::*;
use crate::command::spawn_metadata_env;
use std::sync::Mutex;

/// The server drops these at startup; a client's own value must still
/// reach the children that run for it.
#[test]
fn every_dropped_identity_var_comes_back_from_the_client() {
    for key in AGENT_IDENTITY_ENV_VARS {
        assert!(CLIENT_TERMINAL_ENV_VARS.contains(key), "{key}");
    }
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn client_terminal_env_replaces_inherited_identity_and_exports_aliases() {
    let mut command = jcode_env::command("hook");
    command.env("HERDR_PANE_ID", "stale-pane");
    command.env("TMUX_PANE", "stale-tmux");
    apply_client_terminal_env(
        &mut command,
        &[
            ("HERDR_PANE_ID".to_string(), "client-pane".to_string()),
            ("UNTRUSTED_CLIENT_VAR".to_string(), "ignored".to_string()),
        ],
    );
    let env = command
        .get_envs()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(env["HERDR_PANE_ID"].as_deref(), Some("client-pane"));
    assert_eq!(
        env["JCODE_CLIENT_HERDR_PANE_ID"].as_deref(),
        Some("client-pane")
    );
    assert_eq!(env["TMUX_PANE"], None);
    assert!(!env.contains_key("UNTRUSTED_CLIENT_VAR"));
    assert!(!env.contains_key("JCODE_CLIENT_UNTRUSTED_CLIENT_VAR"));
}

#[test]
fn spawn_metadata_env_reexports_client_terminal_env_with_native_and_client_keys() {
    // A spawn carrying the requesting client's terminal env (#405) should
    // export each var both natively (overriding the spawned process's
    // inherited/stale value) and under a `JCODE_CLIENT_*` alias so hooks can
    // distinguish the client's terminal from the server's.
    let command = TerminalCommand::new("/usr/local/bin/jcode", vec!["--resume".to_string()])
        .kind("swarm-agent")
        .session_id("ses_405")
        .client_terminal_env(vec![
            ("ZELLIJ_SESSION_NAME".to_string(), "sessionB".to_string()),
            ("DISPLAY".to_string(), ":1".to_string()),
        ]);
    let env = spawn_metadata_env(&command, Path::new("/tmp/work"));

    let lookup = |key: &str| {
        env.iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .next_back()
    };

    assert_eq!(lookup("ZELLIJ_SESSION_NAME").as_deref(), Some("sessionB"));
    assert_eq!(
        lookup("JCODE_CLIENT_ZELLIJ_SESSION_NAME").as_deref(),
        Some("sessionB")
    );
    assert_eq!(lookup("DISPLAY").as_deref(), Some(":1"));
    assert_eq!(lookup("JCODE_CLIENT_DISPLAY").as_deref(), Some(":1"));
    // The first-class spawn metadata still flows through.
    assert_eq!(lookup("JCODE_SPAWN_KIND").as_deref(), Some("swarm-agent"));
}

#[test]
fn spawn_metadata_env_without_client_env_has_no_client_keys() {
    let command = TerminalCommand::new("/usr/local/bin/jcode", vec!["--resume".to_string()])
        .kind("resume")
        .session_id("ses_plain");
    let env = spawn_metadata_env(&command, Path::new("/tmp/work"));
    assert!(
        !env.iter().any(|(k, _)| k.starts_with("JCODE_CLIENT_")),
        "no client terminal env should produce no JCODE_CLIENT_* keys"
    );
}

#[test]
#[cfg(unix)]
fn snapshot_client_terminal_env_captures_set_vars_only() {
    let _guard = ENV_LOCK.lock().unwrap();
    {
        jcode_env::set_var("ZELLIJ_SESSION_NAME", "snapshot-test");
        jcode_env::remove_var("TMUX");
    }
    let snapshot = snapshot_client_terminal_env();
    assert!(
        snapshot
            .iter()
            .any(|(k, v)| k == "ZELLIJ_SESSION_NAME" && v == "snapshot-test")
    );
    assert!(!snapshot.iter().any(|(k, _)| k == "TMUX"));
    jcode_env::remove_var("ZELLIJ_SESSION_NAME")
}

#[test]
#[cfg(unix)]
fn detected_resume_terminal_recognizes_ghostty_env() {
    let _guard = ENV_LOCK.lock().unwrap();
    {
        jcode_env::remove_var("HANDTERM_SESSION");
        jcode_env::remove_var("HANDTERM_PID");
        jcode_env::remove_var("KITTY_PID");
        jcode_env::remove_var("WEZTERM_EXECUTABLE");
        jcode_env::remove_var("WEZTERM_PANE");
        jcode_env::remove_var("ALACRITTY_WINDOW_ID");
        jcode_env::set_var("GHOSTTY_RESOURCES_DIR", "/tmp/ghostty");
    }
    #[cfg(target_os = "macos")]
    assert_eq!(detected_resume_terminal().as_deref(), Some("ghostty"));
    jcode_env::remove_var("GHOSTTY_RESOURCES_DIR")
}

#[test]
#[cfg(unix)]
fn tmux_client_context_is_preferred_over_terminal_emulator() {
    let client_env = vec![
        (
            "TMUX".to_string(),
            "/tmp/tmux-1000/default,123,0".to_string(),
        ),
        ("TMUX_PANE".to_string(), "%42".to_string()),
        ("KITTY_PID".to_string(), "1234".to_string()),
    ];

    let candidates = resume_terminal_candidates_with_client_env(&client_env, None);
    assert_eq!(candidates.first().map(String::as_str), Some("tmux"));
    assert_eq!(candidates.get(1).map(String::as_str), Some("kitty"));
}

#[test]
#[cfg(unix)]
fn inner_multiplexers_are_preferred_over_outer_tmux() {
    for (marker, value, expected) in [
        ("ZELLIJ", "0", "zellij"),
        ("STY", "1234.pts-1.host", "screen"),
    ] {
        let client_env = vec![
            (marker.to_string(), value.to_string()),
            ("ZELLIJ_PANE_ID".to_string(), "7".to_string()),
            ("TMUX".to_string(), "/tmp/tmux,1,0".to_string()),
            ("TMUX_PANE".to_string(), "%2".to_string()),
        ];
        let candidates = resume_terminal_candidates_with_client_env(&client_env, None);
        assert_eq!(candidates.first().map(String::as_str), Some(expected));
        assert!(!candidates.iter().any(|candidate| candidate == "tmux"));
    }
}

#[test]
#[cfg(unix)]
fn term_program_detects_supported_emulators_cross_platform() {
    for (value, expected) in [
        ("ghostty", "ghostty"),
        ("kitty", "kitty"),
        ("WezTerm", "wezterm"),
        ("Alacritty", "alacritty"),
    ] {
        let env = vec![("TERM_PROGRAM".to_string(), value.to_string())];
        assert_eq!(
            detected_resume_terminal_with_client_env(&env).as_deref(),
            Some(expected)
        );
    }
}

#[test]
#[cfg(unix)]
fn explicit_terminal_override_stays_ahead_of_tmux() {
    let client_env = vec![
        (
            "TMUX".to_string(),
            "/tmp/tmux-1000/default,123,0".to_string(),
        ),
        ("TMUX_PANE".to_string(), "%42".to_string()),
    ];

    let candidates = resume_terminal_candidates_with_client_env(&client_env, Some("wezterm"));
    assert_eq!(candidates.first().map(String::as_str), Some("wezterm"));
    assert_eq!(candidates.get(1).map(String::as_str), Some("tmux"));
}

#[test]
#[cfg(unix)]
fn authoritative_non_tmux_client_context_ignores_server_tmux() {
    let client_env = vec![("TERM".to_string(), "xterm-256color".to_string())];

    let candidates = resume_terminal_candidates_with_client_env(&client_env, None);
    assert!(!candidates.iter().any(|candidate| candidate == "tmux"));
}

#[test]
#[cfg(unix)]
fn tmux_context_without_current_pane_uses_emulator_fallbacks() {
    let client_env = vec![
        (
            "TMUX".to_string(),
            "/tmp/tmux-1000/default,123,0".to_string(),
        ),
        ("KITTY_PID".to_string(), "1234".to_string()),
    ];

    let candidates = resume_terminal_candidates_with_client_env(&client_env, None);
    assert_eq!(candidates.first().map(String::as_str), Some("kitty"));
    assert!(!candidates.iter().any(|candidate| candidate == "tmux"));
}

#[test]
#[cfg(unix)]
fn herdr_context_is_preferred_over_outer_emulator_and_tmux() {
    let client_env = vec![
        ("HERDR_ENV".to_string(), "1".to_string()),
        ("HERDR_PANE_ID".to_string(), "w2:p7".to_string()),
        ("KITTY_PID".to_string(), "1234".to_string()),
        ("TMUX".to_string(), "/tmp/tmux,1,0".to_string()),
        ("TMUX_PANE".to_string(), "%3".to_string()),
    ];

    let candidates = resume_terminal_candidates_with_client_env(&client_env, None);
    assert_eq!(candidates.first().map(String::as_str), Some("herdr"));
    assert!(!candidates.iter().any(|candidate| candidate == "tmux"));
}

#[test]
#[cfg(unix)]
fn missing_tmux_binary_falls_back_to_detected_emulator() {
    let _guard = ENV_LOCK.lock().unwrap();
    let previous_terminal = jcode_env::var_os("JCODE_TERMINAL");
    jcode_env::remove_var("JCODE_TERMINAL");
    let command = TerminalCommand::new("/usr/local/bin/jcode", vec![]).client_terminal_env(vec![
        (
            "TMUX".to_string(),
            "/tmp/tmux-1000/default,123,0".to_string(),
        ),
        ("TMUX_PANE".to_string(), "%42".to_string()),
        ("KITTY_PID".to_string(), "1234".to_string()),
    ]);
    let mut attempts = Vec::new();

    let result =
        spawn_command_in_new_terminal_with(&command, Path::new("/work/dir"), |candidate| {
            let program = candidate.get_program().to_string_lossy().into_owned();
            attempts.push(program.clone());
            if program == "tmux" {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            } else {
                Ok(())
            }
        });

    match previous_terminal {
        Some(value) => jcode_env::set_var("JCODE_TERMINAL", value),
        None => jcode_env::remove_var("JCODE_TERMINAL"),
    }
    assert!(matches!(result, Ok(true)));
    assert_eq!(attempts, vec!["tmux", "kitty"]);
}

#[test]
#[cfg(unix)]
fn tmux_spawn_opens_right_split_in_requesting_pane() {
    let command = TerminalCommand::new(
        "/usr/local/bin/jcode",
        vec!["--resume".to_string(), "ses_tmux".to_string()],
    )
    .client_terminal_env(vec![
        (
            "TMUX".to_string(),
            "/tmp/tmux-1000/default,123,0".to_string(),
        ),
        ("TMUX_PANE".to_string(), "%42".to_string()),
    ])
    .runtime_env(vec![
        (
            "JCODE_HOME".to_string(),
            "/tmp/home with spaces/it's 🧪".to_string(),
        ),
        ("JCODE_SOCKET".to_string(), "/tmp/custom.sock".to_string()),
    ]);

    let cmd = build_spawn_command("tmux", &command, Path::new("/work/dir"))
        .expect("tmux spawn command should build");
    assert_eq!(cmd.get_program().to_string_lossy(), "tmux");
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec![
            "split-window",
            "-h",
            "-t",
            "%42",
            "-c",
            "/work/dir",
            "env",
            "-u",
            "JCODE_API_SOCKET",
            "-u",
            "JCODE_NO_AUTO_UPDATE",
            "JCODE_HOME=/tmp/home with spaces/it's 🧪",
            "JCODE_SOCKET=/tmp/custom.sock",
            "/usr/local/bin/jcode",
            "--resume",
            "ses_tmux",
        ]
    );
    assert_eq!(env_value(&cmd, "TMUX_PANE").as_deref(), Some("%42"));
}

#[test]
#[cfg(unix)]
fn zellij_spawn_opens_right_pane_with_resume_command() {
    let command = TerminalCommand::new(
        "/opt/jcode",
        vec!["--resume".to_string(), "ses-zellij".to_string()],
    );
    let cmd = build_spawn_command("zellij", &command, Path::new("/work/tree")).unwrap();
    let args: Vec<_> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "action",
            "new-pane",
            "--direction",
            "right",
            "--cwd",
            "/work/tree",
            "--",
            "/opt/jcode",
            "--resume",
            "ses-zellij",
        ]
    );
}

#[test]
#[cfg(unix)]
fn screen_spawn_opens_window_in_requesting_session() {
    let command = TerminalCommand::new(
        "/opt/Jcode App/jcode",
        vec!["--resume".to_string(), "ses screen".to_string()],
    )
    .client_terminal_env(vec![("STY".to_string(), "1234.pts-1.host".to_string())]);
    let cmd = build_spawn_command("screen", &command, Path::new("/work/a b")).unwrap();
    let args: Vec<_> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        &args[..6],
        ["-S", "1234.pts-1.host", "-X", "screen", "sh", "-lc"]
    );
    assert_eq!(
        args[6],
        "cd '/work/a b' && exec '/opt/Jcode App/jcode' '--resume' 'ses screen'"
    );
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn linux_ghostty_spawn_preserves_cwd_and_resume_command() {
    let command = TerminalCommand::new(
        "/opt/jcode",
        vec!["--resume".to_string(), "ses-ghostty".to_string()],
    );
    let cmd = build_spawn_command("ghostty", &command, Path::new("/work/tree")).unwrap();
    let args: Vec<_> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "--working-directory=/work/tree",
            "-e",
            "/opt/jcode",
            "--resume",
            "ses-ghostty",
        ]
    );
}

#[test]
#[cfg(unix)]
fn herdr_spawn_splits_calling_pane_and_runs_resume_command() {
    let command = TerminalCommand::new(
        "/usr/local/bin/jcode",
        vec!["--resume".to_string(), "ses herdr".to_string()],
    )
    .client_terminal_env(vec![
        ("HERDR_ENV".to_string(), "1".to_string()),
        ("HERDR_PANE_ID".to_string(), "w2:p7".to_string()),
        (
            "HERDR_BIN_PATH".to_string(),
            "/opt/herdr/bin/herdr".to_string(),
        ),
    ])
    .fresh_spawn();

    let cmd = build_spawn_command("herdr", &command, Path::new("/work/a b"))
        .expect("herdr spawn command should build");
    assert_eq!(cmd.get_program().to_string_lossy(), "sh");
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args[0], "-c");
    assert!(args[1].contains("pane split --current --direction right"));
    assert!(args[1].contains("pane run \"$pane_id\""));
    assert_eq!(args[2], "jcode-herdr-spawn");
    assert_eq!(args[3], "/opt/herdr/bin/herdr");
    assert_eq!(args[4], "/work/a b");
    assert_eq!(
        args[5],
        "'/usr/local/bin/jcode' '--resume' 'ses herdr' && exit"
    );
    assert_eq!(env_value(&cmd, "JCODE_FRESH_SPAWN").as_deref(), Some("1"));
}
