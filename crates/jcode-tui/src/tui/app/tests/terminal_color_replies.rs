use super::*;

#[derive(Clone, Copy, Debug)]
enum Dispatch {
    Local,
    Remote,
    Disconnected,
}

/// Run `check` once per key dispatcher with a function that presses a key.
fn for_each_dispatch(mut check: impl FnMut(Dispatch, &dyn Fn(&mut App, KeyCode, KeyModifiers))) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let remote = std::cell::RefCell::new(crate::tui::backend::RemoteConnection::dummy());
    for dispatch in [Dispatch::Local, Dispatch::Remote, Dispatch::Disconnected] {
        check(dispatch, &|app, code, modifiers| {
            match dispatch {
                Dispatch::Local => app.handle_key(code, modifiers),
                Dispatch::Remote => {
                    rt.block_on(app.handle_remote_key(code, modifiers, &mut remote.borrow_mut()))
                }
                Dispatch::Disconnected => {
                    super::super::remote::handle_disconnected_key(app, code, modifiers)
                }
            }
            .unwrap();
        });
    }
}

#[test]
fn terminal_color_replies_let_alt_bracket_jump_to_the_next_prompt() {
    with_temp_jcode_home(|| {
        let _render_lock = scroll_render_test_lock();
        for_each_dispatch(|dispatch, press| {
            let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 20);
            render_and_snap(&app, &mut terminal);
            press(&mut app, KeyCode::Char('['), KeyModifiers::ALT);
            assert!(app.auto_scroll_paused, "{dispatch:?}");
            press(&mut app, KeyCode::Char(']'), KeyModifiers::ALT);
            assert!(!app.auto_scroll_paused, "{dispatch:?}");
            assert!(app.input.is_empty(), "{dispatch:?}");
        });
    });
}

#[test]
fn terminal_color_replies_keep_text_typed_after_alt_bracket() {
    with_temp_jcode_home(|| {
        for_each_dispatch(|dispatch, press| {
            for text in ["x", "1", "10", "10 items", "11;rgb:0/1", "1]"] {
                let mut app = create_test_app();
                app.is_processing = true;
                app.queue_mode = true;
                press(&mut app, KeyCode::Char(']'), KeyModifiers::ALT);
                for ch in text.chars() {
                    press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
                }
                press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
                assert_eq!(app.queued_messages, [text], "{dispatch:?}");
                assert!(app.input.is_empty(), "{dispatch:?}");
            }
            let mut app = create_test_app();
            for ch in ['1', '2'] {
                press(&mut app, KeyCode::Char(']'), KeyModifiers::ALT);
                press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
            }
            press(&mut app, KeyCode::Left, KeyModifiers::NONE);
            assert_eq!(
                (app.input.as_str(), app.cursor_pos),
                ("12", 1),
                "{dispatch:?}"
            );
        });
    });
}

#[test]
fn terminal_color_replies_leave_typed_digits_to_an_open_history_search() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.open_prompt_history_search();
        app.handle_key(KeyCode::Char(']'), KeyModifiers::ALT)
            .unwrap();
        for ch in "11".chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE)
                .unwrap();
        }
        let query = &app.prompt_history_search.as_ref().unwrap().query;
        assert!(query.ends_with("11"), "{query:?}");
        assert!(app.input.is_empty());
    });
}

#[test]
fn terminal_color_replies_show_held_text_on_the_next_tick() {
    with_temp_jcode_home(|| {
        for_each_dispatch(|dispatch, press| {
            let mut app = create_test_app();
            press(&mut app, KeyCode::Char(']'), KeyModifiers::ALT);
            press(&mut app, KeyCode::Char('1'), KeyModifiers::NONE);
            app.terminal_reply_filter.held_at = Instant::now().checked_sub(Duration::from_secs(60));
            match dispatch {
                Dispatch::Local => {
                    super::super::local::handle_tick(&mut app);
                }
                Dispatch::Remote => {
                    let mut remote = crate::tui::backend::RemoteConnection::dummy();
                    tokio::runtime::Handle::current()
                        .block_on(super::super::remote::handle_tick(&mut app, &mut remote));
                }
                // Covered next to the disconnected event loop.
                Dispatch::Disconnected => {
                    app.release_stale_terminal_reply();
                }
            }
            assert_eq!(app.input, "1", "{dispatch:?}");
        });
    });
}

#[test]
fn terminal_color_replies_preserve_literal_text_and_never_enter_undo() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let literal = "draft ]11;rgb:30/34/46\\";
        super::super::input::insert_input_text(&mut app, literal);
        assert_eq!(app.input, literal);
        app.clear_input_undo_history();
        for reply in [
            "\x1b]11;rgb:3030/3434/4646\x1b\\",
            "\u{9d}10;rgba:a/b/c/d\u{9c}",
        ] {
            for split in (0..=reply.len()).filter(|&i| reply.is_char_boundary(i)) {
                for part in [&reply[..split], &reply[split..]] {
                    super::super::input::handle_text_input(&mut app, part);
                    assert_eq!(app.input, literal);
                    assert_eq!(app.cursor_pos, literal.len());
                    assert!(app.input_undo_stack.is_empty());
                }
            }
        }
        super::super::input::handle_text_paste(&mut app, "a\x1b]11;rgb:00/11/22\x07b".into());
        assert_eq!(app.input, format!("{literal}ab"));
        super::super::input::insert_input_text(&mut app, "\x1b]11;rgb:00/11");
        app.undo_input_change();
        assert_eq!(app.input, literal);
        super::super::input::handle_text_paste(
            &mut app,
            "a\nb\nc\nd\ne\x1b]11;rgb:0/1/2\x07".into(),
        );
        assert_eq!(app.pasted_contents.last().unwrap(), "a\nb\nc\nd\ne");
    });
}

#[test]
fn terminal_color_replies_split_across_pastes_skip_the_placeholder() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let paste = "a\nb\nc\nd\ne";
        super::super::input::handle_text_paste(&mut app, format!("{paste}\x1b]11;rgb:00/11"));
        let placeholder = "[pasted 5 lines]";
        assert_eq!(app.input, placeholder);
        assert_eq!(app.pasted_contents, [paste]);
        let undo = app.input_undo_stack.clone();
        super::super::input::handle_text_paste(&mut app, "/22\x1b\\".into());
        assert_eq!(app.input, placeholder);
        assert_eq!(app.cursor_pos, placeholder.len());
        assert_eq!(app.input_undo_stack, undo);
        app.undo_input_change();
        assert!(app.input.is_empty());
    });
}

#[test]
fn terminal_color_replies_leave_disconnected_drafts_and_undo_untouched() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        super::super::input::insert_input_text(&mut app, "draft");
        app.cursor_pos = 2;
        let undo = app.input_undo_stack.clone();
        assert!(!undo.is_empty());
        let mut key = |ch, modifiers| {
            super::super::remote::handle_disconnected_key(&mut app, KeyCode::Char(ch), modifiers)
                .unwrap();
        };
        key(']', KeyModifiers::ALT);
        for ch in "11;rgb:0000/0000/0000".chars() {
            key(ch, KeyModifiers::NONE);
        }
        key('\\', KeyModifiers::ALT);
        assert_eq!(app.input, "draft");
        assert_eq!(app.cursor_pos, 2);
        assert_eq!(app.input_undo_stack, undo);
    });
}

#[test]
fn terminal_color_replies_stay_out_of_local_and_remote_key_dispatch() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        for client in [false, true] {
            let mut app = create_test_app();
            app.set_input_for_test("draft ");
            let mut key = |code, modifiers| {
                if client {
                    rt.block_on(app.handle_remote_key(code, modifiers, &mut remote))
                        .unwrap();
                } else {
                    app.handle_key(code, modifiers).unwrap();
                }
            };
            for (end, modifiers) in [('\\', KeyModifiers::ALT), ('g', KeyModifiers::CONTROL)] {
                key(KeyCode::Char(']'), KeyModifiers::ALT);
                for ch in "11;rgb:0000/0000/0000".chars() {
                    key(KeyCode::Char(ch), KeyModifiers::NONE);
                }
                key(KeyCode::Char(end), modifiers);
            }
            assert_eq!(app.input, "draft ");
            assert!(app.input_undo_stack.is_empty());
        }
    });
}
