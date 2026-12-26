// Purpose: Follow a turn that runs unasked while a client that approves native calls attaches.
// Invariants: The fake CLI runs each command by the permission mode it has then, and every command that ran is in its `ran` file.
use super::harness::*;
use super::*;
use jcode_provider_core::{LaterApprover, ToolApprovalBinding};
use std::sync::{Arc, Mutex};

/// Item 9. The client comes once the first command ran.
#[tokio::test]
async fn a_client_that_comes_during_a_turn_answers_from_its_next_call_on() {
    for (case, full, said, ran, asked) in [
        ("it asks", false, "first unasked, second deny", "first\n", 1),
        (
            "full access",
            true,
            "first unasked, second allow",
            "first\nsecond\n",
            0,
        ),
        ("the CLI cannot be told", false, "", "first\n", 0),
    ] {
        let fake = Fake::new();
        if case == "the CLI cannot be told" {
            std::fs::write(fake.root.join("refuse-mode"), "").unwrap();
        }
        let provider = fake.provider();
        let commands = Arc::new(Mutex::new(vec![]));
        let (seen, first) = (Arc::clone(&commands), fake.root.join("ran"));
        let later = LaterApprover {
            arrives: Arc::new(move || {
                let first = first.clone();
                Box::pin(async move {
                    while !first.exists() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
            }),
            binding: Arc::new(move || {
                let seen = Arc::clone(&seen);
                Box::pin(async move {
                    // It is asked its access, and the CLI's question waits.
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    ToolApprovalBinding {
                        full_access: full,
                        approver: Some(Arc::new(move |_, _, input: Value| {
                            seen.lock().unwrap().push(input["command"].clone());
                            Box::pin(async { Some(false) })
                        })),
                        ..Default::default()
                    }
                })
            }),
        };
        provider.bind_tool_approval(ToolApprovalBinding {
            later: Some(later),
            ..Default::default()
        });
        let events = run_turn(&provider, &[Message::user("late-host")], None).await;
        assert_eq!(launched_permission_mode(&fake), "bypassPermissions");
        let really = std::fs::read_to_string(fake.root.join("ran")).unwrap();
        assert_eq!(
            (text(&events).as_str(), really.as_str()),
            (said, ran),
            "{case}"
        );
        assert_eq!(commands.lock().unwrap().len(), asked, "{case}");
        let stopped = errors(&events)
            .iter()
            .any(|(e, _)| e.contains("was stopped"));
        assert_eq!(stopped, case == "the CLI cannot be told", "{events:?}");
        assert_eq!(fake.launches().len(), 1, "{case}: sent twice");
        provider.shutdown().await;
    }
}
