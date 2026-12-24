// Purpose: Exercise in-stream quota errors, wraparound, home return and exclusion policy.
// Invariants: Failover in one session cannot mutate a sibling session or silently cross to another provider.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn in_stream_claude_usage_limit_triggers_account_failover() {
    with_account_failover_env(|| {
        let labels = store_claude_accounts(3);
        assert_eq!(labels, ["claude-otter", "claude-fox", "claude-panda"]);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 3 * 3600 + 17 * 60;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at },
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, false);

        let rt = enter_test_runtime();
        let text = complete_text(&rt, &a).expect("the turn must finish on another account");
        assert_eq!(text, "hi from claude-fox");
        assert_eq!(world.labels_for("A"), ["claude-otter", "claude-fox"]);
        assert_eq!(
            a.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-fox".to_string()),
            "only this session is pinned to the next account"
        );
        assert_eq!(
            a.account_failover_home(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-otter".to_string())
        );
        let notices = a.drain_startup_notices();
        assert!(
            notices.iter().any(|notice| notice
                == &format!(
                    "⚡ This window moved from claude-otter to claude-fox (claude-otter resets {})",
                    clock(resets_at)
                )),
            "{notices:?}"
        );
        // The stored default and the process-wide override are untouched.
        assert_eq!(crate::auth::claude::get_active_account_override(), None);
        assert_eq!(
            crate::auth::claude::active_account_label().as_deref(),
            Some("claude-otter")
        );
    });
}

#[test]
fn in_stream_codex_usage_limit_reached_triggers_account_failover() {
    with_account_failover_env(|| {
        let labels = store_openai_accounts(2);
        assert_eq!(labels, ["openai-otter", "openai-fox"]);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 2 * 3600;
        world.set(
            "openai-otter",
            FakeAccountBehavior::InStreamUsageLimitEvent { resets_at },
        );
        let a = account_session(&world, "A", ActiveProvider::OpenAI, false);

        let rt = enter_test_runtime();
        let text = complete_text(&rt, &a).expect("the turn must finish on openai-fox");
        assert_eq!(text, "hi from openai-fox");
        assert_eq!(world.labels_for("A"), ["openai-otter", "openai-fox"]);
        assert_eq!(
            a.account_pin(AccountProviderKind::OpenAi)
                .map(|pin| pin.label),
            Some("openai-fox".to_string())
        );
        assert_eq!(crate::auth::codex::get_active_account_override(), None);
        assert_eq!(
            crate::auth::codex::active_account_label().as_deref(),
            Some("openai-otter")
        );
    });
}

#[test]
fn failover_moves_only_this_session() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 3600;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at },
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        let b = account_session(&world, "B", ActiveProvider::Claude, false);
        b.set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new("claude-panda", None)),
        )
        .unwrap();

        let rt = enter_test_runtime();
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");

        // B keeps its own pin, the default is still otter, no global override.
        assert_eq!(
            b.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-panda".to_string())
        );
        assert_eq!(crate::auth::claude::get_active_account_override(), None);
        assert_eq!(
            crate::auth::claude::active_account_label().as_deref(),
            Some("claude-otter")
        );
        assert!(b.drain_startup_notices().is_empty());
        assert!(
            b.account_failover_home(AccountProviderKind::Claude)
                .is_none()
        );
        assert_eq!(complete_text(&rt, &b).unwrap(), "hi from claude-panda");
        assert_eq!(world.labels_for("B"), ["claude-panda"]);
    });
}

#[test]
fn rotation_skips_exhausted_and_wraps() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let now = chrono::Utc::now().timestamp();
        let rt = enter_test_runtime();

        // X on otter runs out: otter is recorded exhausted, X moves to fox.
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: now + 3600,
            },
        );
        let x = account_session(&world, "X", ActiveProvider::Claude, false);
        x.set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new("claude-otter", None)),
        )
        .unwrap();
        assert_eq!(complete_text(&rt, &x).unwrap(), "hi from claude-fox");
        assert_eq!(world.labels_for("X"), ["claude-otter", "claude-fox"]);

        // Y on panda (the last account) runs out. The rotation wraps to the
        // start (otter), skips otter because it is known to be exhausted
        // until its reset, and lands on fox. Otter gets no doomed request.
        world.set("claude-otter", FakeAccountBehavior::Ok);
        world.set(
            "claude-panda",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: now + 7200,
            },
        );
        let y = account_session(&world, "Y", ActiveProvider::Claude, false);
        y.set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new("claude-panda", None)),
        )
        .unwrap();
        assert_eq!(complete_text(&rt, &y).unwrap(), "hi from claude-fox");
        assert_eq!(world.labels_for("Y"), ["claude-panda", "claude-fox"]);
    });
}

#[test]
fn all_exhausted_error_names_earliest_reset_without_unapproved_cross_provider_switch() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let now = chrono::Utc::now().timestamp();
        let fox_reset = now + 3600 + 12 * 60;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: now + 3 * 3600,
            },
        );
        world.set(
            "claude-fox",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: fox_reset,
            },
        );
        world.set(
            "claude-panda",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: now + 2 * 3600,
            },
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, true);

        let rt = enter_test_runtime();
        let err = complete_text(&rt, &a).expect_err("every Claude account is out");
        // A cross-provider offer needs a pool-approved exact route (the
        // auto-switch pool); this fixture has none, so the error carries the
        // reason instead of a prompt.
        let text = format!("{err:#}");
        let reason = crate::provider::parse_failover_prompt_message(&text)
            .map(|prompt| prompt.reason)
            .unwrap_or(text);
        assert!(
            reason.contains("All 3 Claude accounts are out of usage."),
            "{reason}"
        );
        assert!(
            reason.contains(&format!("First reset: claude-fox at {}", clock(fox_reset))),
            "{reason}"
        );
        assert_eq!(
            world.labels_for("A"),
            ["claude-otter", "claude-fox", "claude-panda"],
            "each account is tried once, nothing is sent to OpenAI"
        );
        assert_eq!(
            a.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-panda".to_string()),
            "the last explicitly approved account stays selected"
        );
        assert_eq!(
            a.account_failover_home(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-otter".to_string())
        );
    });
}

/// F-B2-1: a daemon restart forgot which account was spent, so the session went
/// home early and failed over once more.
#[test]
fn a_restarted_daemon_stays_off_a_spent_account_until_its_reset() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 3;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at },
        );
        let rt = enter_test_runtime();
        let before = account_session(&world, "A", ActiveProvider::Claude, false);
        assert_eq!(complete_text(&rt, &before).unwrap(), "hi from claude-fox");

        let restart = || {
            reset_account_failover_globals();
            // Start-up refreshes are spawned on this runtime and never polled.
            let startup = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            startup.block_on(async { drop(MultiProvider::new_with_auth_status(<_>::default())) });
            let kind = AccountProviderKind::Claude;
            let after = account_session(&world, "B", ActiveProvider::Claude, false);
            after
                .set_account_pin(kind, before.account_pin(kind))
                .unwrap();
            after.set_account_failover_home(kind, before.account_failover_home(kind));
            after.return_account_home_if_reset()
        };
        assert!(restart().is_empty(), "claude-otter is still out of usage");
        std::thread::sleep(std::time::Duration::from_millis(3_200));
        assert_eq!(restart(), [AccountProviderKind::Claude]);

        // Another subscription under the same label is not the one that ran out.
        let kind = AccountProviderKind::Claude;
        crate::provider::account_failover::record_account_exhausted(
            kind,
            "claude-otter",
            Some(resets_at + 3600),
        );
        assert!(restart().is_empty());
        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            email: Some("someone-else@example.com".into()),
            ..crate::auth::claude::list_accounts().unwrap().remove(0)
        })
        .unwrap();
        assert_eq!(restart(), [kind]);
    });
}

#[test]
fn returns_home_after_reset_at_turn_start() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 2;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at },
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        let rt = enter_test_runtime();
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");

        // Before the reset: stay on fox.
        assert!(a.return_account_home_if_reset().is_empty());
        assert_eq!(
            a.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-fox".to_string())
        );

        std::thread::sleep(std::time::Duration::from_millis(2_200));
        world.set("claude-otter", FakeAccountBehavior::Ok);
        assert_eq!(
            a.return_account_home_if_reset(),
            vec![AccountProviderKind::Claude]
        );
        assert_eq!(
            a.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-otter".to_string())
        );
        assert!(
            a.account_failover_home(AccountProviderKind::Claude)
                .is_none()
        );
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-otter");

        // Config off: never returns on its own.
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: chrono::Utc::now().timestamp() + 1,
            },
        );
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");
        write_provider_config("account_failover_return_home = false");
        std::thread::sleep(std::time::Duration::from_millis(1_200));
        assert!(a.return_account_home_if_reset().is_empty());
        assert_eq!(
            a.account_pin(AccountProviderKind::Claude)
                .map(|pin| pin.label),
            Some("claude-fox".to_string())
        );
    });
}

#[test]
fn session_failover_off_disables_rotation() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let resets_at = chrono::Utc::now().timestamp() + 3600;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at },
        );
        let rt = enter_test_runtime();

        // This session turned failover off: the usage-limit error reaches the
        // consumer unchanged and no other account is tried.
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        a.set_account_failover(Some(false));
        let err = complete_text(&rt, &a).expect_err("failover is off for this session");
        assert!(err.to_string().contains("429"), "{err:#}");
        assert_eq!(world.labels_for("A"), ["claude-otter"]);
        assert_eq!(a.account_pin(AccountProviderKind::Claude), None);

        // Another session with the config default (on) still moves.
        let b = account_session(&world, "B", ActiveProvider::Claude, false);
        assert_eq!(complete_text(&rt, &b).unwrap(), "hi from claude-fox");

        // Session on, config off: the session value wins.
        write_provider_config("same_provider_account_failover = false");
        reset_account_failover_globals();
        let c = account_session(&world, "C", ActiveProvider::Claude, false);
        c.set_account_failover(Some(true));
        assert_eq!(complete_text(&rt, &c).unwrap(), "hi from claude-fox");
    });
}

#[test]
fn rejected_login_moves_window_but_excluded_source_stays_manual() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let world = Arc::new(FakeAccountWorld::default());
        world.set(
            "claude-otter",
            FakeAccountBehavior::SyncError(
                "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed.",
            ),
        );
        let rt = enter_test_runtime();

        // A rejected login cannot recover by retrying: this window moves on.
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");
        assert_eq!(world.labels_for("A"), ["claude-otter", "claude-fox"]);
        assert_eq!(crate::auth::claude::get_active_account_override(), None);

        // A source the user moved out of the auto-switch pool stays manual.
        clear_provider_unavailable_for_label("claude", "claude-otter");
        let mut pool = crate::auth::account_pool::AccountPool::load();
        pool.excluded.push("claude:claude-otter".to_string());
        pool.save().unwrap();
        let b = account_session(&world, "B", ActiveProvider::Claude, false);
        let _ = complete_text(&rt, &b).expect_err("excluded source does not move");
        assert_eq!(world.labels_for("B"), ["claude-otter"]);
        assert_eq!(b.account_pin(AccountProviderKind::Claude), None);
    });
}
