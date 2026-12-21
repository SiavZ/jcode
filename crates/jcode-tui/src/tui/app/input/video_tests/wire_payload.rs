// Purpose: Verify video payloads survive remote submission, queueing and forks.
use super::*;

#[test]
fn video_remote_enter_queue_and_fork_keep_the_wire_payload() {
    with_local_env(|| {
        let (_dir, video, _) = fixtures();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (prefix, busy, modifiers) in [
            ("", false, KeyModifiers::NONE),
            ("", true, KeyModifiers::CONTROL),
            ("/fork ", false, KeyModifiers::NONE),
            ("/btw ", true, KeyModifiers::CONTROL),
        ] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.is_processing = busy;
            let mut remote = RemoteConnection::dummy();
            enable_video(&mut remote);
            remote.mark_history_loaded();
            if prefix.is_empty() {
                app.set_input_for_test(video.display().to_string());
            } else {
                app.set_input_for_test(prefix);
                app.handle_paste(video.display().to_string());
                paste_guard::expire_for_test();
            }
            rt.block_on(remote::handle_remote_key(
                &mut app,
                KeyCode::Enter,
                modifiers,
                &mut remote,
            ))
            .unwrap();
            // Wire text leaves out owned markers (44a05e5f73); /btw and /fork
            // route their prompt from the routing text, which keeps them.
            if !prefix.is_empty() {
                if busy {
                    assert_eq!(app.queued_commands, ["/btw"]);
                    assert_eq!(app.queued_command_attachments, [vec![clip()]]);
                    app.is_processing = false;
                    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
                }
                let split = app.pending_split_prompt.unwrap();
                assert_eq!(split.content, "[video 1]");
                assert_eq!(split.images, [clip()]);
                // Restore the actual child submission, not just the parent-side queue.
                let id = format!("video-split-{}-{busy}", std::process::id());
                App::save_startup_submission_for_session(&id, split.content, split.images);
                let mut child = App::new_for_remote(Some(id));
                let mut connection = RemoteConnection::dummy();
                let peer = connection.take_dummy_peer().unwrap();
                let request_id = connection.next_request_id_for_test();
                connection.mark_history_loaded();
                rt.block_on(remote::process_remote_followups(
                    &mut child,
                    &mut connection,
                ));
                assert!(child.submit_input_on_startup);
                assert_eq!(child.pending_images, [clip()]);
                assert_eq!(connection.next_request_id_for_test(), request_id);
                enable_video(&mut connection);
                rt.block_on(remote::process_remote_followups(
                    &mut child,
                    &mut connection,
                ));
                assert!(!child.submit_input_on_startup);
                assert_eq!(connection.next_request_id_for_test(), request_id + 1);
                rt.block_on(async {
                    use tokio::io::{AsyncBufReadExt, BufReader};
                    let mut line = String::new();
                    tokio::time::timeout(
                        Duration::from_secs(2),
                        BufReader::new(peer).read_line(&mut line),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                    let crate::protocol::Request::Message {
                        content, images, ..
                    } = serde_json::from_str(&line).unwrap()
                    else {
                        panic!("expected child prompt");
                    };
                    assert_eq!(content, "[video 1]");
                    assert_eq!(images, [clip()]);
                });
            } else if busy {
                assert_eq!(app.queued_messages, [""]);
                assert_eq!(app.queued_message_images, [clip()]);
                assert!(app.queued_commands.is_empty());
            } else {
                assert!(app.side_pane_images().is_empty());
                let sent = app.rate_limit_pending_message.unwrap();
                assert_eq!(sent.content, "");
                assert_eq!(sent.images, [clip()]);
            }
        }
    });
}
