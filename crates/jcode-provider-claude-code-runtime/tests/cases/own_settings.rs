// Purpose: Launch an instance with its own `--settings` and check what jcode adds to them.
// Invariants: Only the subagent defaults are added, each only when those settings leave it out, and never through argv or their file.
use super::*;

const MODEL: &str = "CLAUDE_CODE_SUBAGENT_MODEL";
const NO_CAP: &str = "CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP";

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
/// choice, also beside custom settings about other things. What those settings
/// name wins.
#[tokio::test]
async fn own_settings_keep_the_subagent_default_and_their_own_model() {
    let inherit = json!({NO_CAP: "1", MODEL: "inherit"});
    let haiku = json!({NO_CAP: "1", MODEL: "haiku"});
    let sonnet = json!({MODEL: "sonnet"});
    for (named, instance_model, separator, added) in [
        (json!({}), None, " ", inherit.clone()),
        (json!({}), None, "=", inherit),
        (json!({}), Some("haiku"), " ", haiku),
        (sonnet.clone(), None, " ", json!({NO_CAP: "1"})),
        (sonnet, Some("haiku"), "=", json!({NO_CAP: "1"})),
        (json!({NO_CAP: "0"}), None, " ", json!({MODEL: "inherit"})),
        (json!({NO_CAP: "0", MODEL: "sonnet"}), None, " ", json!({})),
    ] {
        let fake = Fake::new();
        let path = fake.root.join("mine.json");
        let mut own = json!({"env": {"MY_TOKEN": "s3cret"}, "spinnerTipsEnabled": false});
        for (key, value) in named.as_object().unwrap() {
            own["env"][key] = value.clone();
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
        let mut expected = vec![json!({"env": added})];
        expected.retain(|settings| settings["env"] != json!({}));
        assert_eq!(applied, expected, "{named} {instance_model:?}");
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
