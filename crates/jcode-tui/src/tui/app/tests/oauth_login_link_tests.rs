// Purpose: resolve every wrapped OAuth URL row to its owning card's complete target.
// Invariants: Refresh and removal retire stale targets. Terminal controls and non-HTTP schemes are rejected.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/oauth_login_link_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: ratatui [test]
// └── external: unicode_width [test]
use super::*;
use ratatui::backend::Backend;

fn native_wire(previous: &ratatui::buffer::Buffer, next: &ratatui::buffer::Buffer) -> String {
    let mut bytes = Vec::new();
    ratatui::backend::CrosstermBackend::new(&mut bytes)
        .draw(previous.diff(next).into_iter())
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn wrapped_oauth_urls_open_complete_targets_from_each_card() {
    with_temp_jcode_home(|| {
        let _render_lock = scroll_render_test_lock();
        let urls = [
            "https://first.example.invalid/oauth/authorize?client_id=fixture&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A1234%2Fcallback&state=fixture-first&code_challenge=fixture-challenge-first",
            "https://second.example.invalid/oauth/authorize?client_id=fixture&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A5678%2Fcallback&state=fixture-second&code_challenge=fixture-challenge-second",
        ];
        for show_link_urls in [false, true] {
            let mut config = crate::config::Config::default();
            config.display.show_link_urls = show_link_urls;
            config.save().unwrap();
            for width in [28, 43, 70] {
                let mut app = create_test_app();
                for (index, url) in urls.iter().enumerate() {
                    app.show_oauth_login_progress(
                        &format!("Claude login {index}"),
                        "界Claude",
                        None,
                        url,
                        false,
                        false,
                        "Paste callback code here",
                        "Fixture only",
                    );
                    let message = app.display_messages.len() - 1;
                    assert!(app.toggle_swarm_message_expand(message));
                }
                let backend = ratatui::backend::TestBackend::new(width, 96);
                let mut terminal = ratatui::Terminal::new(backend).unwrap();
                render_and_snap(&app, &mut terminal);
                let buffer = terminal.backend().buffer();
                let mut native = buffer.clone();
                crate::tui::ui::apply_native_oauth_links(&mut native, &app);
                let wire = native_wire(&ratatui::buffer::Buffer::empty(*buffer.area()), &native);
                let mut tail = wire.as_str();
                while let Some((_, rest)) = tail.split_once("\x1b]8;;") {
                    let (target, rest) = rest.split_once("\x1b\\").unwrap();
                    assert!(
                        target.is_empty() || urls.contains(&target),
                        "OSC target must be complete"
                    );
                    tail = rest;
                }
                let mut first_rows = Vec::new();
                for row in 0..buffer.area().height {
                    let line = (0..buffer.area().width)
                        .map(|column| buffer[(column, row)].symbol())
                        .collect::<String>();
                    if let Some(byte) = line.find("https://") {
                        first_rows.push((
                            unicode_width::UnicodeWidthStr::width(&line[..byte]) as u16,
                            row,
                        ));
                    }
                }
                assert_eq!(
                    first_rows.len(),
                    urls.len(),
                    "both URL starts must be visible"
                );
                for ((column, row), expected) in first_rows.into_iter().zip(urls) {
                    let opening = format!("\x1b]8;;{expected}\x1b\\");
                    assert!(native[(column + 2, row)].symbol().starts_with(&opening));
                    assert!(
                        native[(column + 2, row)]
                            .symbol()
                            .ends_with("\x1b]8;;\x1b\\")
                    );
                    let mut opened = Vec::new();
                    assert!(app.try_open_link_at_with(column + 2, row, |url| {
                        opened.push(url.to_string());
                        Ok::<_, String>(())
                    }));
                    let continuation = (0..width)
                        .find(|column| {
                            crate::tui::ui::link_target_from_screen_with_state(
                                *column,
                                row + 1,
                                &app,
                            )
                            .as_deref()
                                == Some(expected)
                        })
                        .expect("continuation row must keep its complete target");
                    assert!(
                        native[(continuation, row + 1)]
                            .symbol()
                            .starts_with(&opening)
                    );
                    assert!(app.try_open_link_at_with(continuation, row + 1, |url| {
                        opened.push(url.to_string());
                        Ok::<_, String>(())
                    }));
                    assert_eq!(opened, [expected, expected]);
                }
            }
        }
    });
}

#[test]
fn native_oauth_links_refresh_hidden_targets_and_clear_on_card_removal() {
    with_temp_jcode_home(|| {
        let _render_lock = scroll_render_test_lock();
        let mut app = create_test_app();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(50, 30)).unwrap();
        let urls = [
            "https://example.invalid/oauth?state=first",
            "https://example.invalid/oauth?state=second",
        ];
        let mut frames = Vec::new();
        for url in urls {
            app.show_oauth_login_progress(
                "Claude login",
                "界Claude",
                None,
                url,
                false,
                false,
                "Paste code",
                "",
            );
            render_and_snap(&app, &mut terminal);
            let mut buffer = terminal.backend().buffer().clone();
            crate::tui::ui::apply_native_oauth_links(&mut buffer, &app);
            assert!(
                buffer
                    .content
                    .iter()
                    .any(|cell| cell.symbol().contains(url))
            );
            frames.push(buffer);
        }
        let changed = native_wire(&frames[0], &frames[1]);
        assert!(changed.contains(urls[1]));
        assert!(!changed.contains(urls[0]));
        app.finish_login_progress("Claude login", "Login complete".into());
        render_and_snap(&app, &mut terminal);
        let mut removed = terminal.backend().buffer().clone();
        crate::tui::ui::apply_native_oauth_links(&mut removed, &app);
        let cleanup = native_wire(&frames[1], &removed);
        assert!(!cleanup.contains("\x1b]8;;"));
        assert!(!frames[1].diff(&removed).is_empty());
        assert!(
            removed
                .content
                .iter()
                .all(|cell| !cell.symbol().contains("\x1b]8;;"))
        );
    });
}

#[test]
fn native_oauth_targets_reject_terminal_controls_and_non_http_schemes() {
    with_temp_jcode_home(|| {
        let _render_lock = scroll_render_test_lock();
        let mut app = create_test_app();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(50, 30)).unwrap();
        app.show_oauth_login_progress(
            "Claude login",
            "Claude",
            None,
            "https://example.invalid/oauth",
            false,
            false,
            "Paste code",
            "",
        );
        render_and_snap(&app, &mut terminal);
        let plain = terminal.backend().buffer().clone();
        for target in [
            "https://example.invalid/\x1b]0;injected\x07",
            "https://example.invalid/\u{9c}",
            "https://example.invalid/\nnext",
            "https://example.invalid/a b",
            "javascript:alert(1)",
            "relative/path",
        ] {
            app.show_oauth_login_progress(
                "Claude login",
                "Claude",
                None,
                target,
                false,
                false,
                "Paste code",
                "",
            );
            let mut buffer = plain.clone();
            crate::tui::ui::apply_native_oauth_links(&mut buffer, &app);
            assert_eq!(
                buffer, plain,
                "invalid target must not reach terminal bytes"
            );
        }
    });
}
