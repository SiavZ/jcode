// Purpose: Drive discovery through multiple fake CLI instances and changing initialize responses.
// Invariants: Require uncached forced refresh, scoped routes and uninterrupted live turns.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

pub(super) async fn refresh_live_catalog(
    fake: &Fake,
    provider: &ClaudeCodeProvider,
    first_model: &str,
    second_model: &str,
) {
    use jcode_base::bus::{Bus, BusEvent};
    let fork = provider.fork();
    assert!(
        !provider
            .available_models_display()
            .contains(&first_model.into())
    );
    fake.catalog(first_model);
    jcode_base::bus::reset_models_updated_publish_state_for_tests();
    let mut updates = Bus::global().subscribe();
    let (first, second) = tokio::join!(provider.prefetch_models(), fork.prefetch_models());
    first.unwrap();
    second.unwrap();
    assert_eq!(
        fake.launches().len(),
        1,
        "concurrent prefetch shares a probe"
    );
    assert_eq!(provider.available_models_for_switching(), vec![first_model]);
    assert_eq!(fork.available_models_display(), vec![first_model]);
    assert!(
        fake.inputs()
            .iter()
            .all(|row| row["message"]["type"] != "user")
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(updates.recv().await.unwrap(), BusEvent::ModelsUpdated) {
                break;
            }
        }
    })
    .await
    .expect("discovery must notify attached pickers");

    let first_turn = run_turn(provider, &[Message::user("text")], None).await;
    assert_eq!(text(&first_turn), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 2);
    fake.catalog(second_model);
    provider.prefetch_models().await.unwrap();
    assert_eq!(fake.launches().len(), 2, "a fresh cache skips the probe");
    let summary = provider.refresh_model_catalog().await.unwrap();
    assert_eq!(summary.models_added_names, vec![second_model]);
    assert_eq!(summary.models_removed_names, vec![first_model]);
    assert_eq!(fork.available_models_display(), vec![second_model]);
    let second_turn = run_turn(
        provider,
        &[
            Message::user("text"),
            Message::assistant_text(&text(&first_turn)),
            Message::user("text again"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&second_turn), "Hello from fake claude");
    assert_eq!(
        fake.launches().len(),
        3,
        "refresh must preserve the live conversation child"
    );
    assert_eq!(provider.available_models_display(), vec![second_model]);

    for response in [
        json!({"subtype": "error", "error": "authentication_failed"}),
        json!({"subtype": "success", "response": {"models": []}}),
        json!({"subtype": "success", "response": {"models": "malformed"}}),
    ] {
        std::fs::write(fake.root.join("initialize.json"), response.to_string()).unwrap();
        assert!(provider.refresh_model_catalog().await.is_err());
        assert_eq!(provider.available_models_display(), vec![second_model]);
        assert_eq!(fork.available_models_display(), vec![second_model]);
    }
}

pub(super) async fn scoped_routes(fake: &Fake, ids: [&str; 2]) -> Vec<String> {
    let mut instances = Vec::new();
    for id in ids {
        let path = fake.root.join(format!("{id}.json"));
        std::fs::write(
            &path,
            json!({"subtype": "success", "response": {
                "models": [{"value": "future", "resolvedModel": format!("claude-future-{id}-2099")}]
            }})
            .to_string(),
        )
        .unwrap();
        instances.push(ClaudeCodeInstance {
            id: id.into(),
            env: [(
                "FAKE_CLAUDE_CATALOG_FILE".into(),
                path.display().to_string(),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        });
    }
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        instances,
        default_instance: "work".into(),
        ..fake.settings()
    });
    provider.prefetch_models().await.unwrap();
    let fork = provider.fork();
    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    assert!(
        !provider
            .available_models_display()
            .contains(&"claude-future-work-2099".into())
    );
    provider.prefetch_models().await.unwrap();
    assert_eq!(
        provider.available_models_display(),
        vec!["claude-future-personal-2099"]
    );
    assert_eq!(
        fork.available_models_display(),
        vec!["claude-future-work-2099"]
    );
    assert_eq!(fake.launches().len(), 2);

    // Routes come from each instance's own catalog, not the active one's.
    let routes_for = |method: &str| -> Vec<String> {
        provider
            .model_routes()
            .into_iter()
            .filter(|route| route.api_method == method)
            .map(|route| route.model)
            .collect()
    };
    assert_eq!(routes_for("claude-code"), vec!["claude-future-work-2099"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-future-personal-2099"]
    );
    let catalog = |id: &str, model: &str| {
        let body = json!({"subtype": "success", "response": {
            "models": [{"value": "next", "resolvedModel": model}]
        }});
        std::fs::write(fake.root.join(format!("{id}.json")), body.to_string()).unwrap();
    };
    // Forced refresh while pinned to `personal` still re-probes `work`.
    catalog("work", "claude-next-work-2100");
    catalog("personal", "claude-next-personal-2100");
    provider.refresh_model_catalog().await.unwrap();
    assert_eq!(routes_for("claude-code"), vec!["claude-next-work-2100"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-next-personal-2100"]
    );
    // Another instance failing keeps its last good routes.
    std::fs::write(fake.root.join("work.json"), "{").unwrap();
    catalog("personal", "claude-last-personal-2101");
    provider.refresh_model_catalog().await.unwrap();
    assert_eq!(routes_for("claude-code"), vec!["claude-next-work-2100"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-last-personal-2101"]
    );
    // A signed-out active instance listed first still lets later ones refresh.
    catalog("personal", "claude-after-failure-2102");
    assert!(fork.refresh_model_catalog().await.is_err());
    routes_for("claude-code:personal")
}
