// Purpose: Exercise live counts, task reordering, agent messaging, scoped stop controls and output tails.
// Invariants: Keep selection on the same task after refresh and reject symlinked output in temporary fixtures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: tempfile [test]
// └── external: unicode_width [test]
use super::*;
use crate::protocol::SwarmMemberStatus;
use crate::tui::{BackgroundTaskRow, BackgroundTaskRowStatus};
use ratatui::backend::TestBackend;
use unicode_width::UnicodeWidthStr;

fn shell(id: &str, label: &str, status: BackgroundTaskRowStatus) -> ShellTask {
    ShellTask {
        task_id: id.into(),
        label: label.into(),
        status,
        runtime_secs: Some(75),
        exit_code: (status == BackgroundTaskRowStatus::Completed).then_some(0),
        error: None,
        output: Some(vec!["line one".into(), "line two".into()]),
    }
}

fn agent(id: &str, name: &str, status: &str) -> SwarmMemberStatus {
    let mut member = SwarmMemberStatus {
        session_id: id.into(),
        friendly_name: Some(name.into()),
        status: status.into(),
        detail: None,
        task_label: None,
        role: None,
        is_headless: None,
        live_attachments: None,
        status_age_secs: None,
        output_tail: Some("thinking\n\nwriting tests".into()),
        report_back_to_session_id: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    };
    member.runtime.elapsed_secs = Some(9);
    member
}

fn snapshot() -> TasksSnapshot {
    use BackgroundTaskRowStatus::*;
    TasksSnapshot {
        native: Vec::new(),
        shells: vec![
            shell("old", "cargo build", Completed),
            shell("bg1", "sleep 40", Running),
        ],
        agents: vec![
            agent("s1", "fox", "running"),
            agent("s2", "owl", "completed"),
        ],
        taken_at: None,
    }
}

#[test]
fn native_agents_show_streamed_output_and_use_scoped_controls() {
    let mut data = TasksSnapshot::default();
    data.native.push(jcode_provider_core::ProviderTask {
        task_id: "native-agent".into(),
        run_id: "01".into(),
        description: "Review diff".into(),
        kind: "local_agent".into(),
        status: "running".into(),
        output: "Child findings\n".into(),
    });
    let mut dialog = Dialog::tasks(data.clone());
    assert_eq!(press(&mut dialog, KeyCode::Enter), DialogKey::Handled);
    assert_eq!(route(&dialog), Route::TaskProvider("native-agent".into()));
    assert!(
        screen(&dialog, 100, dialog.desired_height(100))
            .join("\n")
            .contains("Child findings")
    );
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Provider("native-agent".into(), "01".into()))
    );
    assert_eq!(press(&mut dialog, KeyCode::Enter), DialogKey::Handled);
    data.native[0].status = "completed".into();
    dialog.set_tasks(data);
    assert_eq!(press(&mut dialog, KeyCode::Char('x')), DialogKey::Handled);
}

#[test]
fn agents_can_be_messaged_from_the_task_list_without_switching_sessions() {
    let mut dialog = Dialog::tasks(snapshot());
    let index = dialog
        .stack
        .last()
        .unwrap()
        .items
        .iter()
        .position(|item| {
            matches!(&item.action,
        Some(ItemAction::Open(Route::TaskAgent(id))) if id=="s1")
        })
        .unwrap();
    dialog.stack.last_mut().unwrap().selected = index;
    assert_eq!(
        press(&mut dialog, KeyCode::Char('m')),
        DialogKey::MessageAgent("s1".into())
    );
    assert_eq!(route(&dialog), Route::Tasks);
}

fn press(dialog: &mut Dialog, code: KeyCode) -> DialogKey {
    dialog.handle_key(code, KeyModifiers::empty())
}

fn route(dialog: &Dialog) -> Route {
    dialog.stack.last().unwrap().route.clone()
}

fn screen(dialog: &Dialog, width: u16, height: u16) -> Vec<String> {
    let mut terminal = ratatui::Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| dialog.render(frame, frame.area()))
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            // A wide glyph's trailing cell is padding, not a second column.
            let mut row = String::new();
            let mut x = 0;
            while x < width {
                let symbol = buffer[(x, y)].symbol();
                row.push_str(symbol);
                x += symbol.width().max(1) as u16;
            }
            row.trim_end().to_string()
        })
        .collect()
}

#[test]
fn pill_text_counts_shells_agents_and_mixed() {
    assert_eq!(tasks::pill_text(0, 0), None);
    assert_eq!(tasks::pill_text(1, 0).as_deref(), Some("1 shell"));
    assert_eq!(tasks::pill_text(3, 0).as_deref(), Some("3 shells"));
    assert_eq!(
        tasks::pill_text(0, 1).as_deref(),
        Some("1 background agent")
    );
    assert_eq!(
        tasks::pill_text(0, 2).as_deref(),
        Some("2 background agents")
    );
    assert_eq!(
        tasks::pill_text(1, 1).as_deref(),
        Some("2 background tasks")
    );
}

#[test]
fn task_pill_counts_only_running_shells_and_live_agents() {
    let row = |status| BackgroundTaskRow {
        task_id: "t".into(),
        label: "x".into(),
        percent: None,
        status,
        completed_at: None,
    };
    let rows = [
        row(BackgroundTaskRowStatus::Running),
        row(BackgroundTaskRowStatus::Completed),
        row(BackgroundTaskRowStatus::Failed),
    ];
    assert_eq!(task_pill(&rows, &[]).as_deref(), Some("1 shell"));
    let agents = [agent("a", "a", "running"), agent("b", "b", "ready")];
    assert_eq!(
        task_pill(&rows[1..], &agents).as_deref(),
        Some("1 background agent")
    );
    assert_eq!(
        task_pill(&rows, &agents).as_deref(),
        Some("2 background tasks")
    );
    assert_eq!(task_pill(&rows[1..], &agents[1..]), None);
    for label in [
        "workflow",
        "workflow-build",
        "subagent-parser",
        "teammate-check",
    ] {
        let mut shell = row(BackgroundTaskRowStatus::Running);
        shell.label = label.into();
        assert_eq!(task_pill(&[shell], &[]).as_deref(), Some("1 shell"));
    }
    for label in ["subagent:", "workflow: Review", "teammate: Research"] {
        let mut native = row(BackgroundTaskRowStatus::Running);
        native.label = label.into();
        assert_eq!(
            task_pill(&[native], &[]).as_deref(),
            Some("1 background agent")
        );
    }
}

#[test]
fn list_groups_running_shells_agents_then_completed() {
    let dialog = Dialog::tasks(snapshot());
    let view = dialog.stack.last().unwrap();
    assert_eq!(view.title, "Background tasks");
    assert_eq!(view.subtitle, "2 background tasks");
    let groups: Vec<_> = view
        .items
        .iter()
        .map(|item| (item.group.clone().unwrap(), item.label.clone()))
        .collect();
    assert_eq!(
        groups,
        [
            ("Shells".to_string(), "sleep 40".to_string()),
            ("Agents".to_string(), "fox".to_string()),
            ("Completed".to_string(), "cargo build".to_string()),
            ("Completed".to_string(), "owl".to_string()),
        ]
    );
    let empty = Dialog::tasks(TasksSnapshot::default());
    assert!(empty.stack.last().unwrap().items.is_empty());
}

#[test]
fn keys_move_open_stop_and_go_back() {
    let mut dialog = Dialog::tasks(snapshot());
    // Selected: the running shell. x stops it.
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Shell("bg1".into()))
    );
    // j/k and arrows move; the agent is next.
    assert_eq!(press(&mut dialog, KeyCode::Char('j')), DialogKey::Handled);
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Agent("s1".into()))
    );
    // A finished task cannot be stopped.
    press(&mut dialog, KeyCode::Down);
    assert_eq!(press(&mut dialog, KeyCode::Char('x')), DialogKey::Handled);
    press(&mut dialog, KeyCode::Up);
    press(&mut dialog, KeyCode::Char('k'));
    // Enter opens the shell's detail page, Esc goes back, Esc again closes.
    assert_eq!(press(&mut dialog, KeyCode::Enter), DialogKey::Handled);
    assert_eq!(route(&dialog), Route::TaskShell("bg1".into()));
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Shell("bg1".into()))
    );
    assert_eq!(press(&mut dialog, KeyCode::Esc), DialogKey::Handled);
    assert_eq!(route(&dialog), Route::Tasks);
    assert_eq!(press(&mut dialog, KeyCode::Esc), DialogKey::Close);
}

#[test]
fn agent_detail_enter_opens_the_agent() {
    let mut dialog = Dialog::tasks(snapshot());
    press(&mut dialog, KeyCode::Down);
    press(&mut dialog, KeyCode::Enter);
    assert_eq!(route(&dialog), Route::TaskAgent("s1".into()));
    assert_eq!(
        press(&mut dialog, KeyCode::Enter),
        DialogKey::EnterAgent("s1".into())
    );
    let rows = screen(&dialog, 60, 20);
    assert!(
        rows.iter()
            .any(|row| row.contains("Status:") && row.contains("running"))
    );
    assert!(rows.iter().any(|row| row.contains("│ writing tests")));
}

#[test]
fn refresh_keeps_detail_and_closes_it_when_the_task_vanishes() {
    let mut dialog = Dialog::tasks(snapshot());
    press(&mut dialog, KeyCode::Enter);
    let mut next = snapshot();
    next.shells[1]
        .output
        .as_mut()
        .unwrap()
        .push("line three".into());
    dialog.set_tasks(next);
    assert_eq!(route(&dialog), Route::TaskShell("bg1".into()));
    let rows = screen(&dialog, 50, 20);
    assert!(
        rows.iter().any(|row| row.contains("│ line three")),
        "{rows:#?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.contains("Runtime:") && row.contains("1m 15s"))
    );
    dialog.set_tasks(TasksSnapshot::default());
    assert_eq!(route(&dialog), Route::Tasks);
}

#[test]
fn rows_and_output_never_exceed_the_width() {
    let mut data = snapshot();
    data.shells[1].label = "npm run build -- --watch 界界界 ".repeat(8);
    data.shells[1].output = Some(vec!["界".repeat(200)]);
    let mut dialog = Dialog::tasks(data);
    for width in [12u16, 24, 40, 80] {
        for row in screen(&dialog, width, 20) {
            assert!(row.width() <= usize::from(width), "{width}: {row}");
        }
    }
    let rows = screen(&dialog, 40, 20);
    let shell_row = rows.iter().find(|row| row.contains('❯')).unwrap();
    assert!(
        shell_row.contains('…') && shell_row.ends_with("1m 15s"),
        "{shell_row}"
    );
    press(&mut dialog, KeyCode::Enter);
    for width in [12u16, 24, 40] {
        for row in screen(&dialog, width, 20) {
            assert!(row.width() <= usize::from(width), "{width}: {row}");
        }
    }
}

#[test]
fn output_tail_keeps_last_non_blank_lines_without_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("task.output");
    let mut text = String::new();
    for n in 0..30 {
        text.push_str(&format!("line {n}\n\n"));
    }
    text.push_str("\x1b[31mred\x1b[0m\nprogress 10%\rprogress 90%\n");
    std::fs::write(&path, text).unwrap();
    let tail = read_output_tail(&path, TAIL_LINES).unwrap();
    assert_eq!(tail.len(), TAIL_LINES);
    assert_eq!(tail[0], "line 22");
    assert_eq!(&tail[8..], ["red", "progress 90%"]);
    assert!(read_output_tail(&dir.path().join("missing"), TAIL_LINES).is_none());
}

#[test]
fn selection_follows_the_task_when_rows_reorder() {
    use BackgroundTaskRowStatus::*;
    let mut dialog = Dialog::tasks(snapshot());
    press(&mut dialog, KeyCode::Down);
    // A new shell lands on top of the list; the agent stays selected.
    let mut next = snapshot();
    next.shells.push(shell("bg2", "npm test", Running));
    dialog.set_tasks(next.clone());
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Agent("s1".into()))
    );
    // The selected shell finishing moves it to Completed: x no longer
    // stops the row that took its place.
    press(&mut dialog, KeyCode::Up);
    press(&mut dialog, KeyCode::Up);
    assert_eq!(
        press(&mut dialog, KeyCode::Char('x')),
        DialogKey::StopTask(TaskTarget::Shell("bg2".into()))
    );
    next.shells[2].status = Completed;
    dialog.set_tasks(next);
    assert_eq!(press(&mut dialog, KeyCode::Char('x')), DialogKey::Handled);
    assert_eq!(press(&mut dialog, KeyCode::Enter), DialogKey::Handled);
    assert_eq!(route(&dialog), Route::TaskShell("bg2".into()));
}

#[test]
fn modified_x_never_stops_a_task() {
    let mut dialog = Dialog::tasks(snapshot());
    for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        assert!(!matches!(
            dialog.handle_key(KeyCode::Char('x'), modifiers),
            DialogKey::StopTask(_)
        ));
    }
    assert_eq!(route(&dialog), Route::Tasks);
}

#[test]
fn detail_status_and_command_stay_on_one_row() {
    let mut data = snapshot();
    data.shells[1].label = "npm run build -- --watch 界界界 ".repeat(8);
    data.shells[1].status = BackgroundTaskRowStatus::Failed;
    data.shells[1].error = Some("process exited after a very long error ".repeat(6));
    let mut dialog = Dialog::tasks(data);
    let shell_row = dialog
        .stack
        .last()
        .unwrap()
        .items
        .iter()
        .position(|item| item.label.starts_with("npm"))
        .unwrap();
    for _ in 0..shell_row {
        press(&mut dialog, KeyCode::Down);
    }
    press(&mut dialog, KeyCode::Enter);
    assert!(matches!(route(&dialog), Route::TaskShell(_)));
    for width in [24u16, 40] {
        let rows = screen(&dialog, width, 24);
        for row in &rows {
            assert!(row.width() <= usize::from(width), "{width}: {row}");
        }
        let status = rows.iter().position(|row| row.contains("Status:")).unwrap();
        let command = rows
            .iter()
            .position(|row| row.contains("Command:"))
            .unwrap();
        assert!(rows[status].ends_with('…'), "{rows:#?}");
        assert!(rows[command].ends_with('…'), "{rows:#?}");
        // No continuation rows between or after them.
        assert_eq!(command - status, 2, "{rows:#?}");
        assert!(!rows[command + 1].contains("npm"), "{rows:#?}");
    }
}

#[test]
fn missing_output_file_says_it_is_not_available_here() {
    let mut data = snapshot();
    data.shells[1].output = None;
    let mut dialog = Dialog::tasks(data);
    press(&mut dialog, KeyCode::Enter);
    assert_eq!(route(&dialog), Route::TaskShell("bg1".into()));
    let rows = screen(&dialog, 60, 20);
    assert!(
        rows.iter()
            .any(|row| row.contains("Output not available from this client")),
        "{rows:#?}"
    );
    let rows = screen(&dialog, 24, 20);
    assert!(
        rows.iter()
            .any(|row| row.contains("Output not") && row.ends_with('…')),
        "{rows:#?}"
    );
}

#[test]
fn task_output_tail_rejects_symlinks_and_preserves_the_latest_short_dialog_rows() {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("output");
    std::fs::write(&output, "old\nlatest\n").unwrap();
    assert_eq!(read_output_tail(&output, 1).unwrap(), ["latest"]);
    #[cfg(unix)]
    {
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&output, &link).unwrap();
        assert!(read_output_tail(&link, 10).is_none());
    }
    let mut tasks = snapshot();
    tasks.shells[1].output = Some((0..10).map(|i| format!("output {i}")).collect());
    let mut dialog = Dialog::tasks(tasks);
    press(&mut dialog, KeyCode::Enter);
    let rendered = screen(&dialog, 90, 12).join("\n");
    assert!(rendered.contains("output 9"), "{rendered}");
}
