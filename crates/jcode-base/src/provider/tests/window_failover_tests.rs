use super::*;

#[test]
fn window_failover_overrides_config_for_startup_stream_errors_without_sending_to_alternates() {
    for global in [false, true] {
        for window in [None, Some(false), Some(true)] {
            for failure in ["429 Too Many Requests", "event:usage_limit_reached"] {
                for split in [false, true] {
                    with_clean_provider_test_env(|| {
                        enter_test_runtime().block_on(async {
                            let _env = GlobalPolicyEnv(std::env::var_os(
                                "JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
                            ));
                            crate::env::set_var(
                                "JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
                                global.to_string(),
                            );
                            crate::config::Config::invalidate_cache();
                            super::super::models::clear_openai_provider_unavailability_for_account_label(None);
                            let _default_cleanup = DefaultCooldown;
                            let (provider, attempts, _cleanup) =
                                account_routing_fixture(&[("openai-otter", failure)]);
                            provider.set_account_failover(window);
                            let result = if split {
                                provider
                                    .complete_split(&[], &[], "static", "dynamic", None)
                                    .await
                            } else {
                                provider.complete(&[], &[], "system", None).await
                            };
                            let error = result.err().expect("source fails before any output");
                            let prompt = parse_failover_prompt_message(&error.to_string());
                            assert_eq!(
                                prompt.is_some(),
                                window.unwrap_or(global),
                                "global={global} window={window:?} split={split} {error}"
                            );
                            if let Some(prompt) = prompt {
                                assert_eq!(
                                    prompt.target_route.as_deref(),
                                    Some("openai-oauth@openai-fox:gpt-5.4")
                                );
                            }
                            assert_eq!(
                                *attempts.lock().unwrap(),
                                ["openai-otter"],
                                "global={global} window={window:?} split={split}: {error:#}"
                            );
                            assert_eq!(
                                auth::codex::active_account_label().as_deref(),
                                Some("openai-otter")
                            );
                        });
                    });
                }
            }
        }
    }
}

struct GlobalPolicyEnv(Option<std::ffi::OsString>);
impl Drop for GlobalPolicyEnv {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            crate::env::set_var("JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER", value);
        } else {
            crate::env::remove_var("JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER");
        }
        crate::config::Config::invalidate_cache();
    }
}

#[test]
fn window_failover_is_copied_but_not_shared_by_provider_forks() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _entered = runtime.enter();
        let (provider, _, _cleanup) = account_routing_fixture(&[]);
        provider.set_account_failover(Some(false));
        let fork = provider.fork();
        assert_eq!(fork.account_failover(), Some(false));
        fork.set_account_failover(Some(true));
        assert_eq!(provider.account_failover(), Some(false));
        assert_eq!(fork.account_failover(), Some(true));
    });
}

#[test]
fn window_failover_persists_clear_default_and_all_startup_snapshot_shapes() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _entered = runtime.enter();
        let (provider, _, _cleanup) = account_routing_fixture(&[]);
        let mut session = crate::session::Session::create(None, None);
        for enabled in [Some(false), Some(true), None] {
            account_failover::set_window_policy(&provider, &mut session, enabled).unwrap();
            assert_eq!(provider.account_failover(), enabled);
            let saved = crate::session::Session::load(&session.id).unwrap();
            assert_eq!(saved.account_failover, enabled);
            let remote = crate::session::Session::load_for_remote_startup(&session.id).unwrap();
            assert_eq!(remote.account_failover, enabled);
            let restored = crate::session::Session::load_startup_stub(&session.id).unwrap();
            assert_eq!(restored.account_failover, enabled);
            let mut child = crate::session::Session::create(Some(session.id.clone()), None);
            child.inherit_provider_route(&saved);
            assert_eq!(child.account_failover, enabled);
            child.save_prepared().unwrap();
            assert_eq!(
                crate::session::Session::load(&child.id)
                    .unwrap()
                    .account_failover,
                enabled
            );
        }
        let old = serde_json::to_value(&session).unwrap();
        let mut old = old.as_object().unwrap().clone();
        old.remove("account_failover");
        let old: crate::session::Session = serde_json::from_value(old.into()).unwrap();
        assert_eq!(old.account_failover, None);
    });
}

#[test]
fn failed_policy_save_changes_neither_runtime_nor_session_policy() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _entered = runtime.enter();
        let (provider, _, _cleanup) = account_routing_fixture(&[]);
        let mut session = crate::session::Session::create(None, None);
        account_failover::set_window_policy(&provider, &mut session, Some(false)).unwrap();
        let path = crate::session::session_path(&session.id).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(account_failover::set_window_policy(&provider, &mut session, Some(true)).is_err());
        assert_eq!(session.account_failover, Some(false));
        assert_eq!(provider.account_failover(), Some(false));
    });
}

struct DefaultCooldown;
impl Drop for DefaultCooldown {
    fn drop(&mut self) {
        super::super::models::clear_openai_provider_unavailability_for_account_label(None);
    }
}
