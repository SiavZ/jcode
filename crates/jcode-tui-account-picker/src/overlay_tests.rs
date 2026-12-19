// Purpose: Verify row mapping, filter behavior and selection across account detail refreshes.
// Invariants: Cover group headers at narrow sizes and require the exact pending target to survive before confirmation.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay_tests.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;
use ratatui::{Terminal, backend::TestBackend};

fn regression_items() -> Vec<AccountPickerItem> {
    (0..12)
        .map(|index| {
            AccountPickerItem::action(
                format!("provider-{index}"),
                format!("Provider {index}"),
                format!("Action {index}"),
                "long subtitle that must never wrap into a mouse row",
                AccountPickerCommand::SubmitInput(format!("/accounts p{index} settings")),
            )
        })
        .collect()
}

#[test]
fn account_focus_and_usage_updates_preserve_search_and_target() {
    let items = ["personal", "work account"]
        .into_iter()
        .map(|label| {
            AccountPickerItem::action(
                "openai",
                "OpenAI",
                format!("Use {label} in this window"),
                "Usage loading",
                AccountPickerCommand::Switch {
                    provider: AccountProviderKind::OpenAi,
                    label: label.into(),
                },
            )
        })
        .collect();
    let mut picker = AccountPicker::new("Accounts", items);
    picker.select_account("openai", Some("work account"));
    assert!(matches!(&picker.selected_item().unwrap().command,
        AccountPickerCommand::Switch { label, .. } if label == "work account"));
    for letter in "work".chars() {
        picker
            .handle_overlay_key(KeyCode::Char(letter), KeyModifiers::empty())
            .unwrap();
    }
    let before = (
        picker.selected,
        picker.filtered.clone(),
        picker.filter.clone(),
    );
    picker.update_account_details(|items| {
        for item in items {
            item.subtitle = "5h 75% left | saved".into();
            item.details = vec![("5h".into(), "75% left; resets tomorrow".into())];
        }
    });
    assert_eq!(
        (
            picker.selected,
            picker.filtered.clone(),
            picker.filter.clone()
        ),
        before
    );
    assert!(
        matches!(picker.handle_overlay_key(KeyCode::Enter, KeyModifiers::empty()).unwrap(),
        OverlayAction::Execute(AccountPickerCommand::Switch { label, .. }) if label == "work account")
    );
}

#[test]
fn usage_updates_preserve_exact_pending_removal_confirmation() {
    let mut picker = AccountPicker::new(
        "Accounts",
        vec![AccountPickerItem::action(
            "openai",
            "OpenAI",
            "Remove work",
            "saved",
            AccountPickerCommand::Remove {
                provider: AccountProviderKind::OpenAi,
                label: "work".into(),
            },
        )],
    );
    picker
        .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    picker.update_account_details(|items| items[0].subtitle = "updated metadata".into());
    assert!(
        matches!(picker.handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty()).unwrap(),
        OverlayAction::Execute(AccountPickerCommand::Remove { label, .. }) if label == "work")
    );
}

#[test]
fn remaining_quota_survives_long_account_names_and_scope_badges() {
    let item = AccountPickerItem::action(
        "openai",
        "OpenAI",
        "Use a very long custom account name in this window",
        "5h 75% left · 7d 25% left | test@example.com - this window - pinned - default",
        AccountPickerCommand::Switch {
            provider: AccountProviderKind::OpenAi,
            label: "a very long custom account name".into(),
        },
    );
    for width in [38, 50, 64, 90] {
        let mut picker = AccountPicker::new("Accounts", vec![item.clone()]);
        let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
        terminal
            .draw(|frame| picker.render_action_list(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = (0..8)
            .flat_map(|y| (0..width).map(move |x| buffer[(x, y)].symbol()))
            .collect::<String>();
        assert!(
            text.contains("5h 75% left"),
            "quota hidden at width {width}: {text}"
        );
    }
}

#[test]
fn physical_rows_keep_every_selection_visible_and_map_mouse_exactly() {
    let mut picker = AccountPicker::new("Accounts", regression_items());
    for height in 1..9 {
        for selection in 0..picker.filtered.len() {
            picker.selected = selection;
            let rows = picker.visible_rows(height);
            assert!(rows.len() <= height as usize);
            assert!(rows.contains(&(selection, false)));
            let mut terminal = Terminal::new(TestBackend::new(32, height + 2)).unwrap();
            terminal
                .draw(|frame| picker.render_action_list(frame, frame.area()))
                .unwrap();
            let area = picker.last_action_list_area.unwrap();
            for (row, &(index, header)) in rows.iter().enumerate() {
                assert_eq!(
                    picker.visible_index_for_action_row(row as u16, height),
                    (!header).then_some(index)
                );
                let marker = terminal.backend().buffer()[(area.x, area.y + row as u16)].symbol();
                assert_eq!(
                    marker,
                    if index == selection && !header {
                        ">"
                    } else {
                        " "
                    }
                );
                picker.selected = selection;
                picker.handle_overlay_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: area.x,
                    row: area.y + row as u16,
                    modifiers: KeyModifiers::empty(),
                });
                assert_eq!(picker.selected, if header { selection } else { index });
                picker.selected = selection;
            }
        }
    }
}

#[test]
fn search_letters_and_empty_enter_never_execute() {
    let mut picker = AccountPicker::new("Accounts", regression_items());
    for letter in "Google work jqk default".chars() {
        assert!(matches!(
            picker
                .handle_overlay_key(KeyCode::Char(letter), KeyModifiers::empty())
                .unwrap(),
            OverlayAction::Continue
        ));
    }
    assert_eq!(picker.filter, "Google work jqk default");
    assert!(picker.filtered.is_empty());
    assert!(matches!(
        picker
            .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap(),
        OverlayAction::Continue
    ));
    for code in [
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
    ] {
        picker
            .handle_overlay_key(code, KeyModifiers::empty())
            .unwrap();
        assert_eq!(picker.selected, 0);
    }
    picker
        .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
        .unwrap();
    for code in [KeyCode::End, KeyCode::PageDown] {
        picker
            .handle_overlay_key(code, KeyModifiers::empty())
            .unwrap();
        assert_eq!(picker.selected, 11);
    }
    picker
        .handle_overlay_key(KeyCode::Home, KeyModifiers::empty())
        .unwrap();
    picker
        .handle_overlay_key(KeyCode::PageUp, KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.selected, 0);
}

#[test]
fn removal_requires_y_and_changes_disarm_for_both_command_forms() {
    for command in [
        AccountPickerCommand::Remove {
            provider: AccountProviderKind::OpenAi,
            label: "exact-work".into(),
        },
        AccountPickerCommand::SubmitInput("/accounts openai remove exact-work".into()),
    ] {
        let item =
            AccountPickerItem::action("openai", "OpenAI", "Remove exact-work", "saved", command);
        let mut picker = AccountPicker::new("Accounts", vec![item]);
        for cancel in [
            KeyCode::Esc,
            KeyCode::Down,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Backspace,
        ] {
            assert!(matches!(
                picker
                    .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                    .unwrap(),
                OverlayAction::Continue
            ));
            assert!(matches!(
                picker
                    .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                    .unwrap(),
                OverlayAction::Continue
            ));
            assert!(picker.removal_confirmation.is_some());
            picker
                .handle_overlay_key(cancel, KeyModifiers::empty())
                .unwrap();
            assert!(picker.removal_confirmation.is_none());
        }
        picker
            .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let text = (0..24)
            .flat_map(|y| (0..80).map(move |x| buffer[(x, y)].symbol()))
            .collect::<String>();
        assert!(text.contains("exact-work"));
        assert!(text.contains("y: confirm removal"));
        picker.handle_overlay_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::empty(),
        });
        assert!(picker.removal_confirmation.is_none());
        picker
            .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        assert!(matches!(
            picker
                .handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty())
                .unwrap(),
            OverlayAction::Execute(_)
        ));
        let mut picker = picker.clone();
        picker
            .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        picker
            .handle_overlay_key(KeyCode::Char('w'), KeyModifiers::empty())
            .unwrap();
        assert!(picker.removal_confirmation.is_none());
    }
}

#[path = "overlay_tests/presentation.rs"]
mod presentation;
