// Purpose: Exercise speed key bindings, provider capabilities and the outgoing remote request.
// Invariants: Clamp local selection, skip unavailable tiers and preserve the draft while switching.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_alt_up_down_cycle_speed_tier_by_default() {
    use crate::tui::TuiState as _;
    let mut app = create_test_app();
    app.speed_switch_keys = crate::tui::keybind::SpeedSwitchKeys {
        increase: Some(crate::tui::keybind::KeyBinding {
            code: KeyCode::Up,
            modifiers: KeyModifiers::ALT,
        }),
        decrease: Some(crate::tui::keybind::KeyBinding {
            code: KeyCode::Down,
            modifiers: KeyModifiers::ALT,
        }),
    };
    app.set_input_for_test("draft");

    app.handle_key(KeyCode::Up, KeyModifiers::ALT).unwrap();

    // The speed key is consumed: no history recall, draft untouched, and a
    // speed notice (or an availability notice for the mock provider) shows.
    assert_eq!(app.input(), "draft");
    let notice = app.status_notice().unwrap_or_default();
    assert!(notice.starts_with("Speed"), "unexpected notice: {notice}");

    app.handle_key(KeyCode::Down, KeyModifiers::ALT).unwrap();
    assert_eq!(app.input(), "draft");
    let notice = app.status_notice().unwrap_or_default();
    assert!(notice.starts_with("Speed"), "unexpected notice: {notice}");
}

#[test]
fn test_local_speed_cycle_walks_standard_fast_ultrafast_and_clamps() {
    use crate::tui::TuiState as _;
    use std::sync::{Arc as StdArc, Mutex as StdMutex};

    #[derive(Clone)]
    struct UltraMock(
        StdArc<StdMutex<Option<String>>>,
        &'static str,
        Vec<&'static str>,
    );

    #[async_trait::async_trait]
    impl Provider for UltraMock {
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[crate::message::ToolDefinition],
            _system: &str,
            _resume_session_id: Option<&str>,
        ) -> Result<crate::provider::EventStream> {
            unimplemented!("UltraMock")
        }
        fn name(&self) -> &str {
            "openai"
        }
        fn model(&self) -> String {
            self.1.to_string()
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(self.clone())
        }
        fn available_service_tiers(&self) -> Vec<&'static str> {
            self.2.clone()
        }
        fn service_tier(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
        fn set_service_tier(&self, tier: &str) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = match tier {
                "off" => None,
                other => Some(other.to_string()),
            };
            Ok(())
        }
    }

    for model in ["gpt-6-astra", "gpt-6.1-sol"] {
        let tier = StdArc::new(StdMutex::new(None));
        let provider: Arc<dyn Provider> = Arc::new(UltraMock(
            tier.clone(),
            model,
            vec!["priority", "ultrafast", "flex"],
        ));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.speed_switch_keys = crate::tui::keybind::SpeedSwitchKeys {
            increase: Some(crate::tui::keybind::KeyBinding {
                code: KeyCode::Up,
                modifiers: KeyModifiers::ALT,
            }),
            decrease: Some(crate::tui::keybind::KeyBinding {
                code: KeyCode::Down,
                modifiers: KeyModifiers::ALT,
            }),
        };

        let press = |app: &mut App, code| {
            app.handle_key(code, KeyModifiers::ALT).unwrap();
            (
                tier.lock().unwrap().clone(),
                app.status_notice().unwrap_or_default(),
            )
        };

        assert_eq!(
            press(&mut app, KeyCode::Up),
            (Some("priority".into()), "Speed: Fast ○●○".into())
        );
        assert_eq!(
            press(&mut app, KeyCode::Up),
            (Some("ultrafast".into()), "Speed: Ultrafast ○○●".into())
        );
        assert_eq!(
            press(&mut app, KeyCode::Up),
            (
                Some("ultrafast".into()),
                "Speed: Ultrafast ○○● (already at max)".into()
            )
        );
        assert_eq!(
            press(&mut app, KeyCode::Down),
            (Some("priority".into()), "Speed: Fast ○●○".into())
        );
        assert_eq!(
            press(&mut app, KeyCode::Down),
            (None, "Speed: Standard ●○○".into())
        );
        assert_eq!(
            press(&mut app, KeyCode::Down),
            (None, "Speed: Standard ●○○ (already at min)".into())
        );

        for (available, expected) in [(vec!["priority", "flex"], Some("priority")), (vec![], None)]
        {
            *tier.lock().unwrap() = None;
            app.provider = Arc::new(UltraMock(tier.clone(), model, available));
            app.handle_key(KeyCode::Up, KeyModifiers::ALT).unwrap();
            app.handle_key(KeyCode::Up, KeyModifiers::ALT).unwrap();
            assert_eq!(tier.lock().unwrap().as_deref(), expected);
        }
    }
}

#[test]
fn test_remote_speed_capabilities_skip_unavailable_rungs() {
    use tokio::io::AsyncBufReadExt;
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (tiers, current, label) in [
        (
            vec!["priority".into(), "flex".into()],
            Some("priority"),
            "Fast",
        ),
        (vec![], None, "Standard"),
    ] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-6-astra".into());
        app.remote_available_service_tiers = Some(tiers);
        app.remote_service_tier = current.map(str::to_string);
        app.speed_switch_keys = crate::tui::keybind::SpeedSwitchKeys {
            increase: Some(crate::tui::keybind::KeyBinding {
                code: KeyCode::Up,
                modifiers: KeyModifiers::ALT,
            }),
            decrease: None,
        };
        rt.block_on(async {
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            let peer = remote.take_dummy_peer().unwrap();
            let mut reader = tokio::io::BufReader::new(peer);
            app.handle_remote_key(KeyCode::Up, KeyModifiers::ALT, &mut remote)
                .await
                .unwrap();
            let notice = app.status_notice().unwrap();
            assert!(
                notice.contains(label) && notice.contains("already at max"),
                "{notice}"
            );
            let mut line = String::new();
            assert!(
                tokio::time::timeout(
                    std::time::Duration::from_millis(20),
                    reader.read_line(&mut line)
                )
                .await
                .is_err()
            );
        });
    }
}

#[test]
fn test_remote_alt_up_sends_next_speed_tier_over_the_wire() {
    use tokio::io::AsyncBufReadExt;

    let rt = tokio::runtime::Runtime::new().unwrap();
    for model in ["gpt-6-astra", "gpt-6.1-sol"] {
        for (current, expected) in [(None, "priority"), (Some("priority"), "ultrafast")] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.remote_provider_name = Some("openai".to_string());
            app.remote_provider_model = Some(model.to_string());
            app.remote_service_tier = current.map(str::to_string);
            app.speed_switch_keys = crate::tui::keybind::SpeedSwitchKeys {
                increase: Some(crate::tui::keybind::KeyBinding {
                    code: KeyCode::Up,
                    modifiers: KeyModifiers::ALT,
                }),
                decrease: None,
            };
            rt.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                let peer = remote.take_dummy_peer().unwrap();
                let mut reader = tokio::io::BufReader::new(peer);
                app.handle_remote_key(KeyCode::Up, KeyModifiers::ALT, &mut remote)
                    .await
                    .unwrap();
                assert_eq!(app.remote_service_tier.as_deref(), current);
                assert_eq!(
                    app.status_notice(),
                    Some(format!(
                        "Speed: {} requested (waiting for server)",
                        service_tier_display_label(expected)
                    ))
                );
                let mut line = String::new();
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    reader.read_line(&mut line),
                )
                .await
                .expect("speed key must send a wire request")
                .unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], "set_service_tier", "request: {line}");
                assert_eq!(
                    request["service_tier"], expected,
                    "model: {model}, request: {line}"
                );
            });
        }
    }
}
