// Purpose: Exercise shell and AppleScript quoting, hook execution and runtime forwarding.
// Invariants: Keep quoted arguments intact across real fixture scripts and omit unknown runtime keys.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/lib_tests/part_02.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_hook_commands.rs
// ├── crates/jcode-terminal-launch/src/lib_spawn_command.rs
// ├── crates/jcode-terminal-launch/src/lib_tests.rs
// ├── external: sh [test]
// └── external: std [test]
use super::*;

#[test]
#[cfg(unix)]
fn herdr_spawn_adapter_executes_split_then_run_with_quoted_values() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!(
        "jcode-herdr-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temporary Herdr fixture");
    let herdr = dir.join("fake herdr");
    let log = dir.join("calls.log");
    let cwd = dir.join("work a b");
    std::fs::create_dir_all(&cwd).expect("temporary Herdr working directory");
    std::fs::write(
        &herdr,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = pane ] && [ \"$2\" = split ]; then\n  printf '%s\\n' '{{\"result\":{{\"pane\":{{\"pane_id\":\"w9:p12\"}}}}}}'\nfi\n",
            log.display()
        ),
    )
    .expect("write fake Herdr");
    let mut permissions = std::fs::metadata(&herdr).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&herdr, permissions).unwrap();

    let command = TerminalCommand::new(
        "/opt/Jcode App/jcode",
        vec!["--resume".to_string(), "session with spaces".to_string()],
    )
    .client_terminal_env(vec![
        ("HERDR_ENV".to_string(), "1".to_string()),
        ("HERDR_PANE_ID".to_string(), "w1:p1".to_string()),
        ("HERDR_BIN_PATH".to_string(), herdr.display().to_string()),
    ]);
    let mut process = build_spawn_command("herdr", &command, &cwd).expect("build Herdr adapter");
    assert!(process.status().expect("run Herdr adapter").success());

    let calls = std::fs::read_to_string(log).expect("read fake Herdr calls");
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        format!(
            "pane split --current --direction right --cwd {} --focus",
            cwd.display()
        )
    );
    assert_eq!(
        lines[1],
        "pane run w9:p12 '/opt/Jcode App/jcode' '--resume' 'session with spaces' && exit"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn shell_command_quotes_arguments() {
    let shell = shell_command(&["jcode".to_string(), "it's ok".to_string()]);
    #[cfg(unix)]
    assert_eq!(shell, "'jcode' 'it'\"'\"'s ok'");
}

#[test]
#[cfg(not(unix))]
fn windows_candidates_end_with_cmd_fallback() {
    let candidates = resume_terminal_candidates();
    assert!(candidates.contains(&"alacritty".to_string()));
    assert!(candidates.contains(&"wt".to_string()));
    assert_eq!(candidates.last().map(String::as_str), Some("cmd"));
}

#[test]
#[cfg(not(unix))]
fn windows_cmd_fallback_runs_jcode_under_cmd_k() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from(r"C:\Program Files\jcode\jcode.exe"),
        vec!["self-dev".to_string()],
    )
    .title("jcode");
    let cmd = build_spawn_command("cmd", &command, Path::new(r"C:\Users\me")).unwrap();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(&args[..5], ["/C", "start", "jcode", "cmd.exe", "/K"]);
    assert!(args[5].contains(r#""C:\Program Files\jcode\jcode.exe""#));
    assert!(args[5].contains("self-dev"));
}

#[test]
#[cfg(unix)]
fn macos_terminal_inner_script_runs_jcode() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string(), "abc-123".to_string()],
    );
    let script = macos_terminal_inner_script(&command, Path::new("/work/dir"));
    assert_eq!(
        script,
        "cd '/work/dir' && exec '/usr/local/bin/jcode' '--resume' 'abc-123'"
    );
    // Must actually exec jcode, not the broken `open -a Terminal <file>` form.
    assert!(script.contains("exec '/usr/local/bin/jcode'"));
}

#[test]
#[cfg(unix)]
fn macos_terminal_inner_script_injects_fresh_spawn() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string()],
    )
    .fresh_spawn();
    let script = macos_terminal_inner_script(&command, Path::new("/tmp"));
    assert_eq!(
        script,
        "cd '/tmp' && exec env JCODE_FRESH_SPAWN=1 '/usr/local/bin/jcode' '--resume'"
    );
}

#[test]
#[cfg(unix)]
fn macos_terminal_applescript_uses_do_script() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string(), "abc-123".to_string()],
    );
    let applescript = macos_terminal_applescript(&command, Path::new("/work/dir"));
    assert!(applescript.contains("tell application \"Terminal\""));
    assert!(applescript.contains("do script"));
    // The shell's single quotes survive; AppleScript only escapes \\ and ".
    assert!(!applescript.contains("exec \\\""));
    assert!(applescript.contains("'/usr/local/bin/jcode'"));
}

#[test]
fn macos_ghostty_applescript_creates_tab_and_runs_resume_command() {
    let command = TerminalCommand::new(
        "/Applications/jcode's build/jcode",
        vec!["--resume".to_string(), "session ghost".to_string()],
    );

    let applescript = macos_ghostty_applescript(&command, Path::new("/Users/test/work tree"));

    assert!(applescript.contains("tell application \"Ghostty\""));
    assert!(applescript.contains("new tab in front window with configuration cfg"));
    assert!(applescript.contains("select tab createdTab"));
    assert!(applescript.contains("new window with configuration cfg"));
    assert!(
        applescript.contains("set initial working directory of cfg to \"/Users/test/work tree\"")
    );
    assert!(applescript.contains("set command of cfg to \"/bin/bash -lc"));
    assert!(applescript.contains("--resume"));
    assert!(applescript.contains("session ghost"));
    assert!(applescript.contains("jcode'"));
}

#[test]
#[cfg(unix)]
fn macos_ghostty_wrapper_falls_back_when_applescript_fails() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!(
        "jcode-ghostty-fallback-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("open.log");
    for (name, body) in [
        ("osascript", "#!/bin/sh\nexit 1\n".to_string()),
        (
            "open",
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", log.display()),
        ),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    let status = jcode_env::command("/bin/sh")
        .args([
            "-c",
            macos_ghostty_spawn_wrapper(),
            "jcode-ghostty-test",
            "invalid applescript",
            "cd '/work tree' && exec '/opt/jcode' '--resume' 'ses ghost'",
        ])
        .env("PATH", &dir)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "-na\nGhostty\n--args\n-e\n/bin/bash\n-lc\ncd '/work tree' && exec '/opt/jcode' '--resume' 'ses ghost'\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

// Reproduction for issue #203 part 3: when no terminal emulator can be
// spawned, the new-terminal resume path returns Ok(false), which the app
// surfaces as "No terminal found. Resume manually:".
#[test]
fn no_terminal_available_returns_ok_false() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string(), "abc-123".to_string()],
    );
    let result = spawn_command_in_new_terminal_with(&command, Path::new("/tmp"), |_cmd| {
        // Simulate every candidate terminal being absent.
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    });
    assert!(matches!(result, Ok(false)));
}

#[test]
fn parse_hook_command_splits_words_and_quotes() {
    assert_eq!(
        parse_hook_command("tmux new-window --").unwrap(),
        vec!["tmux", "new-window", "--"]
    );
    assert_eq!(
        parse_hook_command("my-hook --label 'two words'").unwrap(),
        vec!["my-hook", "--label", "two words"]
    );
    assert_eq!(
        parse_hook_command(r#"hook "a \"b\" c""#).unwrap(),
        vec!["hook", r#"a "b" c"#]
    );
}

#[test]
fn parse_hook_command_rejects_bad_input() {
    assert!(parse_hook_command("").is_err());
    assert!(parse_hook_command("   ").is_err());
    assert!(parse_hook_command("hook 'unterminated").is_err());
    assert!(parse_hook_command("hook trailing\\").is_err());
}

#[test]
fn hook_spawn_command_appends_program_args_and_exports_metadata() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string(), "ses_abc".to_string()],
    )
    .title("🦊 jcode ses_abc")
    .kind("swarm-agent")
    .session_id("ses_abc")
    .spawn_env("JCODE_SPAWN_SWARM_ID", "swarm-1")
    .fresh_spawn()
    .runtime_env(vec![
        (
            "JCODE_HOME".to_string(),
            "/tmp/hook home/it's 🧪".to_string(),
        ),
        ("JCODE_SOCKET".to_string(), "/tmp/hook.sock".to_string()),
        (
            "JCODE_API_KEY".to_string(),
            "must-not-propagate".to_string(),
        ),
    ]);

    let cmd = build_hook_spawn_command("tmux-hook --flag", &command, Path::new("/work/dir"))
        .expect("hook command should build");

    assert_eq!(cmd.get_program().to_string_lossy(), "tmux-hook");
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Unix serializes the runtime context into the appended argv (see
    // `command_parts`) so remote-control hooks can forward it to the real
    // child; Windows delivers the runtime context through the hook
    // process env instead, so its argv stays the plain target invocation.
    #[cfg(unix)]
    let expected_args = vec![
        "--flag".to_string(),
        "env".to_string(),
        "-u".to_string(),
        "JCODE_API_SOCKET".to_string(),
        "-u".to_string(),
        "JCODE_NO_AUTO_UPDATE".to_string(),
        "JCODE_FRESH_SPAWN=1".to_string(),
        "JCODE_HOME=/tmp/hook home/it's 🧪".to_string(),
        "JCODE_SOCKET=/tmp/hook.sock".to_string(),
        "/usr/local/bin/jcode".to_string(),
        "--resume".to_string(),
        "ses_abc".to_string(),
    ];
    #[cfg(not(unix))]
    let expected_args = vec![
        "--flag".to_string(),
        "/usr/local/bin/jcode".to_string(),
        "--resume".to_string(),
        "ses_abc".to_string(),
    ];
    assert_eq!(args, expected_args);
    assert_eq!(
        cmd.get_current_dir(),
        Some(Path::new("/work/dir")),
        "hook should run in the session working dir"
    );

    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_KIND").as_deref(),
        Some("swarm-agent")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_SESSION_ID").as_deref(),
        Some("ses_abc")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_TITLE").as_deref(),
        Some("🦊 jcode ses_abc")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_CWD").as_deref(),
        Some("/work/dir")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_PROGRAM").as_deref(),
        Some("/usr/local/bin/jcode")
    );
    #[cfg(unix)]
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_COMMAND").as_deref(),
        Some(
            "'env' '-u' 'JCODE_API_SOCKET' '-u' 'JCODE_NO_AUTO_UPDATE' 'JCODE_FRESH_SPAWN=1' 'JCODE_HOME=/tmp/hook home/it'\"'\"'s 🧪' 'JCODE_SOCKET=/tmp/hook.sock' '/usr/local/bin/jcode' '--resume' 'ses_abc'"
        )
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_SWARM_ID").as_deref(),
        Some("swarm-1")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_HOME").as_deref(),
        Some("/tmp/hook home/it's 🧪")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SOCKET").as_deref(),
        Some("/tmp/hook.sock")
    );
    assert_eq!(env_value(&cmd, "JCODE_API_KEY").as_deref(), None);
    assert_eq!(env_value(&cmd, "JCODE_FRESH_SPAWN").as_deref(), Some("1"));
}

#[test]
#[cfg(unix)]
fn contextual_hook_invocation_delivers_runtime_to_executed_child() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!(
        "jcode-hook-runtime-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("target child");
    let output = dir.join("child output");
    std::fs::write(
        &target,
        format!(
            "#!/bin/sh\nprintf '%s|%s|%s' \"${{JCODE_HOME-}}\" \"${{JCODE_SOCKET-}}\" \"$*\" > {}\n",
            sh_escape(&output.to_string_lossy())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();

    let command = TerminalCommand::new(&target, vec!["--resume".into(), "ses quote's 🧪".into()])
        .runtime_env(vec![
            ("JCODE_HOME".into(), "/tmp/home with spaces/it's 🧪".into()),
            ("JCODE_SOCKET".into(), "/tmp/connected socket.sock".into()),
            ("JCODE_API_KEY".into(), "must-not-propagate".into()),
        ]);
    let mut hook = build_hook_spawn_command(
        "sh -c 'exec env -i PATH=/usr/bin:/bin \"$@\"' jcode-hook",
        &command,
        &dir,
    )
    .unwrap();
    assert!(hook.status().unwrap().success());
    assert_eq!(
        std::fs::read_to_string(&output).unwrap(),
        "/tmp/home with spaces/it's 🧪|/tmp/connected socket.sock|--resume ses quote's 🧪"
    );
    assert!(
        !std::fs::read_to_string(&output)
            .unwrap()
            .contains("must-not-propagate")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn builtin_terminal_spawn_exports_metadata_env() {
    let command = TerminalCommand::new(
        std::path::PathBuf::from("/usr/local/bin/jcode"),
        vec!["--resume".to_string(), "ses_abc".to_string()],
    )
    .kind("resume")
    .session_id("ses_abc");

    let cmd = build_spawn_command("kitty", &command, Path::new("/work/dir"))
        .expect("kitty spawn command should build");
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_KIND").as_deref(),
        Some("resume")
    );
    assert_eq!(
        env_value(&cmd, "JCODE_SPAWN_SESSION_ID").as_deref(),
        Some("ses_abc")
    );
}
