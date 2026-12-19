// Purpose: Check local model and fallback selections against persisted account routes.
// Invariants: A selection updates the matching account pin and preserves pins for other routes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// └── external: std [test]
struct AccountRouteTestProvider {
    name: &'static str,
    route: std::sync::RwLock<crate::provider::RouteSelection>,
    pins: std::collections::BTreeMap<String, jcode_provider_core::AccountPin>,
}

#[async_trait::async_trait]
impl Provider for AccountRouteTestProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<jcode_provider_core::EventStream> {
        anyhow::bail!("account route tests never send provider requests")
    }
    fn name(&self) -> &str {
        self.name
    }
    fn model(&self) -> String {
        self.route.read().unwrap().model.clone()
    }
    fn set_route_selection(&self, route: &crate::provider::RouteSelection) -> anyhow::Result<()> {
        anyhow::ensure!(route.api_method != "rejected", "fixture route rejected");
        *self.route.write().unwrap() = route.clone();
        Ok(())
    }
    fn account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        if jcode_provider_core::AccountProviderKind::from_key(self.name) != Some(kind) {
            return None;
        }
        self.pins
            .get(&self.route.read().unwrap().api_method)
            .cloned()
    }
    fn oauth_account_label(&self) -> Option<String> {
        self.account_pin(jcode_provider_core::AccountProviderKind::from_key(self.name).unwrap())
            .map(|pin| pin.label)
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(
            if self
                .account_pin(jcode_provider_core::AccountProviderKind::from_key(self.name).unwrap())
                .is_some()
            {
                jcode_provider_core::ResolvedCredential::Oauth
            } else {
                jcode_provider_core::ResolvedCredential::ApiKey
            },
        )
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            name: self.name,
            route: std::sync::RwLock::new(self.route.read().unwrap().clone()),
            pins: self.pins.clone(),
        })
    }
}

fn assert_local_account_route_pins(picker: bool) {
    with_temp_jcode_home(|| {
        for (key, name, method) in [
            ("openai", "OpenAI", "openai-oauth"),
            ("claude", "Claude", "claude-oauth"),
        ] {
            let pins = ["first", "second"].map(|suffix| {
                let label = if key == "openai" {
                    crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
                        record_id: None,
                        label: suffix.into(),
                        access_token: format!("fixture-{suffix}-access"),
                        refresh_token: format!("fixture-{suffix}-refresh"),
                        id_token: None,
                        account_id: Some(format!("fixture-{suffix}-workspace")),
                        expires_at: Some(i64::MAX),
                        email: None,
                    })
                    .unwrap()
                } else {
                    crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
                        record_id: None,
                        label: suffix.into(),
                        access: format!("fixture-{suffix}-access"),
                        refresh: format!("fixture-{suffix}-refresh"),
                        expires: i64::MAX,
                        email: None,
                        subscription_type: None,
                        scopes: vec![],
                    })
                    .unwrap()
                };
                if key == "openai" {
                    crate::auth::account_pins::openai_pin(&label).unwrap()
                } else {
                    crate::auth::account_pins::claude_pin(&label).unwrap()
                }
            });
            let route = |api_method: String| crate::provider::RouteSelection {
                provider_label: name.into(),
                model: "fixture-model".into(),
                runtime_key: jcode_provider_core::RuntimeKey::from_api_method(
                    &crate::provider::ModelRouteApiMethod::parse(&api_method),
                    name,
                ),
                api_method,
                detail: String::new(),
            };
            for case in ["rejected", "api", "remote", "selected"] {
                let initial = route(format!("{method}@{}", pins[0].label));
                let selected = route(match case {
                    "rejected" => "rejected".into(),
                    "api" => format!("{key}-api"),
                    _ => format!("{method}@{}", pins[1].label),
                });
                let mut app = crate::tui::app::tests::create_test_app();
                app.provider = Arc::new(AccountRouteTestProvider {
                    name,
                    route: std::sync::RwLock::new(initial.clone()),
                    pins: pins
                        .iter()
                        .map(|pin| (format!("{method}@{}", pin.label), pin.clone()))
                        .collect(),
                });
                // Session::save skips untouched sessions; a visible message makes this one persist.
                app.session.add_message(
                    crate::message::Role::User,
                    vec![crate::message::ContentBlock::Text {
                        text: "fixture prompt".into(),
                        cache_control: None,
                    }],
                );
                app.session.route_api_method = Some(initial.api_method.clone());
                app.finalize_model_switch(&initial.routed_model_spec());
                assert_eq!(app.session.account_pins[key], pins[0]);
                let other = if key == "openai" { "claude" } else { "openai" };
                let inactive = jcode_provider_core::AccountPin {
                    label: "inactive".into(),
                    identity: Some("inactive-identity".into()),
                    record_id: None,
                };
                app.session
                    .account_pins
                    .insert(other.into(), inactive.clone());
                app.session.save().unwrap();
                app.is_remote = case == "remote";
                if picker {
                    app.inline_interactive_state = Some(crate::tui::InlineInteractiveState {
                        kind: crate::tui::PickerKind::Model,
                        entries: vec![crate::tui::PickerEntry {
                            name: selected.model.clone(),
                            options: vec![crate::tui::PickerOption {
                                provider: selected.provider_label.clone(),
                                api_method: selected.api_method.clone(),
                                available: true,
                                detail: String::new(),
                                estimated_reference_cost_micros: None,
                            }],
                            action: crate::tui::PickerAction::Model,
                            selected_option: 0,
                            is_current: false,
                            is_default: false,
                            is_favorite: false,
                            recommended: false,
                            recommendation_rank: usize::MAX,
                            usage_score: 0,
                            old: false,
                            created_date: None,
                            effort: None,
                        }],
                        filtered: vec![0],
                        selected: 0,
                        column: 0,
                        filter: String::new(),
                        preview: true,
                        effort_step: None,
                        scoped_route_restore: Vec::new(),
                    });
                    app.handle_inline_interactive_key(
                        crossterm::event::KeyCode::Enter,
                        crossterm::event::KeyModifiers::NONE,
                    )
                    .unwrap();
                    if app
                        .inline_interactive_state
                        .as_ref()
                        .is_some_and(|picker| picker.effort_step.is_some())
                    {
                        app.handle_inline_interactive_key(
                            crossterm::event::KeyCode::Enter,
                            crossterm::event::KeyModifiers::NONE,
                        )
                        .unwrap();
                    }
                } else {
                    app.pending_fallback_offer = Some(PendingFallbackOffer {
                        selection: selected.clone(),
                        target_label: "selected route".into(),
                        from_label: "initial route".into(),
                        remote_resend: None,
                    });
                    assert!(app.apply_pending_fallback_offer());
                }
                let expected = if case == "selected" {
                    &pins[1]
                } else {
                    &pins[0]
                };
                assert_eq!(app.session.account_pins[key], *expected, "{key}/{case}");
                assert_eq!(app.session.account_pins[other], inactive);
                let saved = crate::session::Session::load(&app.session.id).unwrap();
                assert_eq!(saved.account_pins, app.session.account_pins);
                if case == "remote" {
                    assert_eq!(app.pending_route_selection, Some(selected));
                    assert_eq!(
                        app.provider.account_pin(
                            jcode_provider_core::AccountProviderKind::from_key(name).unwrap()
                        ),
                        Some(pins[0].clone())
                    );
                }
            }
        }
    });
}

#[test]
fn local_model_picker_records_selected_account_pin() {
    assert_local_account_route_pins(true);
}

#[test]
fn local_fallback_offer_records_selected_account_pin() {
    assert_local_account_route_pins(false);
}
