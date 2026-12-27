// Purpose: Launch an instance with its own `--settings` and check what jcode adds to them.
// Invariants: Only the subagent model is added, only when those settings name none, and never through argv or their file.
use super::*;

const MODEL: &str = "CLAUDE_CODE_SUBAGENT_MODEL";

/// The requests about settings the CLI read before its first prompt.
fn asked(fake: &Fake) -> Vec<Value> {
    let inputs = fake.inputs().into_iter().map(|row| row["message"].clone());
    inputs
        .take_while(|line| line["type"] != "user")
        .map(|line| line["request"].clone())
        .filter(|request| {
            request["subtype"]
                .as_str()
                .unwrap_or("")
                .contains("settings")
        })
        .collect()
}

/// An unnamed subagent runs on the session's model, or the instance's own
/// choice, also beside custom settings about other things. A model those
/// settings name wins.
#[tokio::test]
async fn own_settings_keep_the_subagent_default_and_their_own_model() {
    for (named, instance_model, separator, added) in [
        (None, None, " ", Some("inherit")),
        (None, None, "=", Some("inherit")),
        (None, Some("haiku"), " ", Some("haiku")),
        (Some("sonnet"), None, " ", None),
        (Some("sonnet"), Some("haiku"), "=", None),
    ] {
        let fake = Fake::new();
        let path = fake.root.join("mine.json");
        let mut own = json!({"env": {"MY_TOKEN": "s3cret"}, "spinnerTipsEnabled": false});
        if let Some(model) = named {
            own["env"][MODEL] = json!(model);
        }
        std::fs::write(&path, own.to_string()).unwrap();
        let mut instance = ClaudeCodeInstance {
            id: "mine".into(),
            launch_args: Some(format!("--settings{separator}{}", path.display())),
            ..ClaudeCodeInstance::default()
        };
        if let Some(model) = instance_model {
            instance.env.insert(MODEL.into(), model.into());
        }
        let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
            default_instance: "mine".into(),
            instances: vec![instance],
            ..fake.settings()
        });
        let events = run_turn(&provider, &[Message::user("text")], None).await;
        provider.shutdown().await;
        assert_eq!(text(&events), "Hello from fake claude", "{events:?}");
        let applied: Vec<Value> = asked(&fake)
            .into_iter()
            .filter(|request| request["subtype"] == "apply_flag_settings")
            .map(|request| request["settings"].clone())
            .collect();
        let expected: Vec<Value> = added
            .map(|model| json!({"env": {MODEL: model}}))
            .into_iter()
            .collect();
        assert_eq!(applied, expected, "{named:?} {instance_model:?}");
        let argv = fake.launches()[0]["argv"].to_string();
        assert!(!argv.contains("s3cret"), "{argv}");
        assert_eq!(argv.matches("--settings").count(), 1, "{argv}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), own.to_string());
    }
}

/// A CLI that does not know the requests runs as before, and one without custom
/// settings is not asked.
#[tokio::test]
async fn the_subagent_default_never_stops_a_launch() {
    for own in [true, false] {
        let fake = Fake::new();
        std::fs::write(fake.root.join("refuse-settings"), "").unwrap();
        let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
            default_instance: "mine".into(),
            instances: vec![ClaudeCodeInstance {
                id: "mine".into(),
                launch_args: own.then(|| "--settings {}".into()),
                ..ClaudeCodeInstance::default()
            }],
            ..fake.settings()
        });
        let events = run_turn(&provider, &[Message::user("text")], None).await;
        provider.shutdown().await;
        assert_eq!(text(&events), "Hello from fake claude", "{events:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
        assert!(own || asked(&fake).is_empty());
    }
}
