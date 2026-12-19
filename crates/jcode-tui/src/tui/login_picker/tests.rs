// Purpose: Exercise overlay bounds, mouse selection and every catalog authentication state.
// Invariants: Leave the background outside the panels intact and match selection to the visible provider.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/login_picker/tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/login_picker/render.rs
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::render::centered_rect;
use super::*;
use ratatui::{Terminal, backend::TestBackend, widgets::Paragraph};

fn buffer_to_text(buffer: &ratatui::buffer::Buffer) -> String {
    let area = buffer.area;
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn test_login_picker_preserves_underlying_background_outside_panels() {
    let mut picker = LoginPicker::with_summary(
        " Login ",
        vec![LoginPickerItem::new(
            1,
            crate::provider_catalog::OPENAI_LOGIN_PROVIDER,
            AuthState::Available,
            "OAuth credentials configured",
        )],
        LoginPickerSummary {
            ready_count: 1,
            ..LoginPickerSummary::default()
        },
    );

    let backend = TestBackend::new(50, 14);
    let mut terminal = Terminal::new(backend).expect("failed to create terminal");
    terminal
        .draw(|frame| {
            let area = frame.area();
            let fill = vec![Line::from("X".repeat(area.width as usize)); area.height as usize];
            frame.render_widget(Paragraph::new(fill), area);
            picker.render(frame);
        })
        .expect("draw failed");

    let overlay = centered_rect(
        OVERLAY_PERCENT_X,
        OVERLAY_PERCENT_Y,
        Rect::new(0, 0, 50, 14),
    );
    let probe = &terminal.backend().buffer()[(overlay.x + overlay.width - 3, overlay.y + 2)];
    assert_eq!(probe.symbol(), "X");
    assert_ne!(probe.bg, Color::Rgb(18, 21, 30));
}

#[test]
fn test_login_picker_mouse_click_selects_visible_provider() {
    let mut picker = LoginPicker::with_summary(
        " Login ",
        vec![
            LoginPickerItem::new(
                1,
                crate::provider_catalog::OPENAI_LOGIN_PROVIDER,
                AuthState::NotConfigured,
                "not configured",
            ),
            LoginPickerItem::new(
                2,
                crate::provider_catalog::CLAUDE_LOGIN_PROVIDER,
                AuthState::Available,
                "OAuth configured",
            ),
        ],
        LoginPickerSummary::default(),
    );

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("failed to create terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("draw failed");

    let list_area = picker
        .last_provider_list_area
        .expect("render should record provider list area");
    picker.handle_overlay_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: list_area.x + 1,
        row: list_area.y + 1,
        modifiers: KeyModifiers::empty(),
    });

    assert_eq!(
        picker.selected_item().map(|item| item.provider.id),
        Some("claude")
    );
}

#[test]
fn login_picker_catalog_state_space_renders_and_executes_every_provider_state() {
    let providers = crate::provider_catalog::login_providers();
    assert!(
        !providers.is_empty(),
        "login provider catalog should not be empty"
    );

    for auth_state in [
        AuthState::Available,
        AuthState::Expired,
        AuthState::NotConfigured,
    ] {
        for (index, provider) in providers.iter().copied().enumerate() {
            let method_detail = format!("state-space detail for {} {auth_state:?}", provider.id);
            let mut picker = LoginPicker::with_summary(
                " Login ",
                vec![LoginPickerItem::new(
                    index + 1,
                    provider,
                    auth_state,
                    method_detail.clone(),
                )],
                LoginPickerSummary {
                    ready_count: usize::from(matches!(auth_state, AuthState::Available)),
                    attention_count: usize::from(matches!(auth_state, AuthState::Expired)),
                    setup_count: usize::from(matches!(auth_state, AuthState::NotConfigured)),
                    recommended_count: usize::from(provider.recommended),
                },
            );

            let backend = TestBackend::new(140, 46);
            let mut terminal = Terminal::new(backend).expect("failed to create terminal");
            terminal
                .draw(|frame| picker.render(frame))
                .expect("draw failed");
            let text = buffer_to_text(terminal.backend().buffer());

            for expected in [
                provider.display_name,
                provider.id,
                provider.auth_kind.label(),
                provider.menu_detail,
                method_detail.as_str(),
                "Press Enter to begin login.",
            ] {
                assert!(
                    text.contains(expected),
                    "login picker missing {expected:?} for provider={} state={auth_state:?}; rendered:\n{text}",
                    provider.id
                );
            }

            match picker
                .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                .expect("enter should be handled")
            {
                OverlayAction::Execute(selected) => assert_eq!(selected.id, provider.id),
                _ => panic!(
                    "Enter should execute provider={} state={auth_state:?}",
                    provider.id
                ),
            }
        }
    }
}
