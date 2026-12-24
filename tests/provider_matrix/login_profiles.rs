// Purpose: Test that the selected login profile wins over stale and competing saved profiles.
// Invariants: A provider that is not OpenAI-compatible must clear the active profile lock.
// Outbound module/file tree:
// tests/provider_matrix/login_profiles.rs
// ├── external: anyhow [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/provider_matrix/profile_fixtures.rs
// └── tests/provider_matrix/test_env.rs
use super::profile_fixtures::{
    CompetingCompatibleState, apply_competing_compatible_state,
    assert_model_picker_has_profile_route, assert_no_active_compatible_profile_lock,
    assert_no_compatible_runtime_profile_env, assert_runtime_profile_env, login_provider_profile,
    non_compatible_login_providers, openai_compatible_login_providers,
    seed_non_compatible_auto_auth, write_profile_login_material,
};
use super::test_env::TestEnv;
use anyhow::Result;
use jcode::auth::AuthStatus;
use jcode::cli::provider_init::{
    ProviderChoice, apply_login_provider_profile_env, choice_for_login_provider,
    init_provider_for_validation,
};
use jcode::provider_catalog::{login_providers, server_bootstrap_login_providers};

#[tokio::test]
async fn provider_matrix_bootstrap_login_profile_survives_auto_daemon_state_space() -> Result<()> {
    let providers = openai_compatible_login_providers(server_bootstrap_login_providers());
    assert!(
        !providers.is_empty(),
        "server bootstrap login surface should include compatible providers"
    );

    for provider in providers {
        let selected = login_provider_profile(provider);
        for competing_state in [
            CompetingCompatibleState::None,
            CompetingCompatibleState::OtherSavedFiles,
            CompetingCompatibleState::OtherSavedFilesAndConfigDefault,
        ] {
            let env = TestEnv::new()?;
            env.clear_profile_keys();
            write_profile_login_material(&env, selected, "selected-bootstrap")?;
            apply_competing_compatible_state(&env, selected, competing_state)?;

            // Client-side bootstrap after a successful interactive login. The
            // actual daemon is spawned as `--provider auto`, so the selected
            // profile must survive the process boundary and auto-init path.
            apply_login_provider_profile_env(provider);
            AuthStatus::invalidate_cache();

            let context = format!(
                "bootstrap provider={} selected={} competing={competing_state:?}",
                provider.id, selected.id
            );
            assert_runtime_profile_env(selected, &context);

            let runtime = init_provider_for_validation(&ProviderChoice::Auto, None)
                .await
                .unwrap_or_else(|err| panic!("auto daemon init failed for {context}: {err}"));

            assert_runtime_profile_env(selected, &context);
            assert_model_picker_has_profile_route(runtime.as_ref(), selected, &context);
        }
    }

    Ok(())
}

#[tokio::test]
async fn provider_matrix_non_compatible_bootstrap_login_clears_stale_compatible_profile_state_space()
-> Result<()> {
    let stale_provider = openai_compatible_login_providers(server_bootstrap_login_providers())
        .into_iter()
        .next()
        .expect("compatible bootstrap provider");
    let stale_profile = login_provider_profile(stale_provider);
    let providers = non_compatible_login_providers(server_bootstrap_login_providers());
    assert!(
        !providers.is_empty(),
        "server bootstrap login surface should include non-compatible providers"
    );

    for provider in providers {
        let env = TestEnv::new()?;
        env.clear_profile_keys();
        write_profile_login_material(&env, stale_profile, "stale-non-compatible")?;
        apply_login_provider_profile_env(stale_provider);
        let context = format!(
            "non-compatible bootstrap provider={} stale_profile={}",
            provider.id, stale_profile.id
        );
        assert_runtime_profile_env(stale_profile, &context);

        apply_login_provider_profile_env(provider);
        AuthStatus::invalidate_cache();
        assert_no_compatible_runtime_profile_env(&context);

        if seed_non_compatible_auto_auth(provider) {
            AuthStatus::invalidate_cache();
            let runtime = init_provider_for_validation(&ProviderChoice::Auto, None)
                .await
                .unwrap_or_else(|err| panic!("auto init failed for {context}: {err}"));
            // Auto-init may legitimately rediscover the stale compatible key file
            // as an additional available route. The bug-prone invariant is that a
            // non-compatible selection must clear the active compatible-profile
            // lock so it cannot force the daemon/model picker to stay on that
            // previous profile.
            assert_no_active_compatible_profile_lock(&context);
            assert!(
                !runtime.model_routes().is_empty(),
                "model picker routes should remain renderable for {context}"
            );
        }
    }

    Ok(())
}

#[tokio::test]
async fn provider_matrix_concurrent_auto_init_preserves_bootstrap_compatible_profile() -> Result<()>
{
    let providers = openai_compatible_login_providers(server_bootstrap_login_providers());
    assert!(!providers.is_empty(), "compatible bootstrap providers");

    for provider in providers {
        let selected = login_provider_profile(provider);
        let env = TestEnv::new()?;
        env.clear_profile_keys();
        write_profile_login_material(&env, selected, "concurrent-auto")?;
        apply_login_provider_profile_env(provider);
        AuthStatus::invalidate_cache();

        let context = format!(
            "concurrent auto init provider={} selected={}",
            provider.id, selected.id
        );
        let (a, b, c, d) = tokio::join!(
            init_provider_for_validation(&ProviderChoice::Auto, None),
            init_provider_for_validation(&ProviderChoice::Auto, None),
            init_provider_for_validation(&ProviderChoice::Auto, None),
            init_provider_for_validation(&ProviderChoice::Auto, None),
        );
        for result in [a, b, c, d] {
            result.unwrap_or_else(|err| panic!("auto init failed for {context}: {err}"));
        }
        assert_runtime_profile_env(selected, &context);
    }

    Ok(())
}

#[tokio::test]
async fn provider_matrix_explicit_compatible_choice_overrides_stale_active_profile_state_space()
-> Result<()> {
    let providers = openai_compatible_login_providers(login_providers().iter().copied());
    assert!(
        providers.len() > 1,
        "provider catalog should include multiple compatible providers"
    );

    for provider in providers.iter().copied() {
        let selected = login_provider_profile(provider);
        let stale_provider = providers
            .iter()
            .copied()
            .find(|candidate| login_provider_profile(*candidate).id != selected.id)
            .expect("stale compatible provider");
        let stale = login_provider_profile(stale_provider);
        let choice = choice_for_login_provider(provider)
            .unwrap_or_else(|| panic!("{} should map to a ProviderChoice", provider.id));

        let env = TestEnv::new()?;
        env.clear_profile_keys();
        write_profile_login_material(&env, selected, "selected-direct")?;
        write_profile_login_material(&env, stale, "stale-direct")?;
        apply_competing_compatible_state(
            &env,
            selected,
            CompetingCompatibleState::OtherSavedFilesAndConfigDefault,
        )?;

        apply_login_provider_profile_env(stale_provider);
        AuthStatus::invalidate_cache();
        let context = format!(
            "explicit choice={} selected={} stale_active={}",
            provider.id, selected.id, stale.id
        );
        assert_runtime_profile_env(stale, &context);

        let runtime = init_provider_for_validation(&choice, None)
            .await
            .unwrap_or_else(|err| panic!("explicit compatible init failed for {context}: {err}"));

        assert_runtime_profile_env(selected, &context);
        assert_model_picker_has_profile_route(runtime.as_ref(), selected, &context);
    }

    Ok(())
}
