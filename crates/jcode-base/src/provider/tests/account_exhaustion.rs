// Purpose: Check short limits, label replacement, exhausted pools and repeated home-account failures.
// Invariants: Do not retry every spent account on the next turn or carry exhaustion across a changed login.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn short_429_offers_failover_without_moving_account() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let rt = enter_test_runtime();

        // An ordinary 429 inside the stream is not account exhaustion: the
        // runtime owns its retries, the error is replayed untouched, and the
        // session stays on its account.
        world.set("claude-otter", FakeAccountBehavior::InStreamShort429);
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        let err = match rt.block_on(a.complete(&billing_test_messages(), &[], "", None)) {
            Err(err) => err,
            Ok(_) => panic!("short 429 should offer a route before another request"),
        };
        assert!(err.to_string().contains("429"), "{err:#}");
        assert_eq!(world.labels_for("A"), ["claude-otter"]);
        assert_eq!(a.account_pin(AccountProviderKind::Claude), None);
        assert!(a.drain_startup_notices().is_empty());

        // Not recorded as exhausted: the next turn goes to the same account.
        world.set("claude-otter", FakeAccountBehavior::Ok);
        models::clear_provider_unavailable_for_label("claude", "claude-otter");
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-otter");

        // A synchronous short 429 does not move the session either, and
        // never touches the process-wide override.
        world.set(
            "claude-otter",
            FakeAccountBehavior::SyncError(
                "Anthropic API error (429 Too Many Requests): rate limited",
            ),
        );
        let b = account_session(&world, "B", ActiveProvider::Claude, false);
        assert!(
            rt.block_on(b.complete(&billing_test_messages(), &[], "", None))
                .is_err()
        );
        assert_eq!(world.labels_for("B"), ["claude-otter"]);
        assert_eq!(b.account_pin(AccountProviderKind::Claude), None);
        assert_eq!(crate::auth::claude::get_active_account_override(), None);
    });
}

#[test]
fn unavailability_is_per_label() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        write_provider_config("same_provider_account_failover = false");
        let world = Arc::new(FakeAccountWorld::default());
        world.set(
            "claude-otter",
            FakeAccountBehavior::SyncError("401 unauthorized: token revoked"),
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        a.set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new("claude-otter", None)),
        )
        .unwrap();
        let b = account_session(&world, "B", ActiveProvider::Claude, false);
        b.set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new("claude-fox", None)),
        )
        .unwrap();
        let rt = enter_test_runtime();

        let _ = complete_text(&rt, &a).expect_err("otter is broken");
        assert_eq!(world.labels_for("A"), ["claude-otter"]);

        // Otter's mark must not block a window on fox.
        assert_eq!(complete_text(&rt, &b).unwrap(), "hi from claude-fox");
        assert_eq!(world.labels_for("B"), ["claude-fox"]);

        // Otter itself stays marked: A's next turn sends nothing to it.
        let _ = complete_text(&rt, &a).expect_err("otter is still marked");
        assert_eq!(world.labels_for("A"), ["claude-otter"]);
        assert!(
            provider_unavailability_detail_for_account_label("claude", Some("claude-otter"))
                .is_some()
        );
        assert!(
            provider_unavailability_detail_for_account_label("claude", Some("claude-fox"))
                .is_none()
        );
    });
}

/// Greptile "Relogin inherits exhausted status": a new subscription logged in
/// under a label that ran out must not inherit its exhausted mark. A token
/// refresh of the same login keeps it.
#[test]
fn relogin_under_exhausted_label_is_not_exhausted() {
    with_account_failover_env(|| {
        let labels = store_claude_accounts(2);
        let otter = labels[0].clone();
        let now = chrono::Utc::now().timestamp();
        crate::provider::account_failover::record_account_exhausted(
            AccountProviderKind::Claude,
            &otter,
            Some(now + 3600),
        );
        assert!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::Claude,
                &otter
            )
            .is_some()
        );

        // Same login, refreshed tokens: still exhausted.
        let mut auth = crate::auth::claude::load_auth_file().unwrap();
        let account = auth
            .anthropic_accounts
            .iter_mut()
            .find(|account| account.label == otter)
            .unwrap();
        account.access = "sk-ant-oat01-REFRESHED".to_string();
        account.refresh = "refresh-rotated".to_string();
        crate::auth::claude::save_auth_file(&auth).unwrap();
        assert!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::Claude,
                &otter
            )
            .is_some(),
            "a token refresh is the same subscription"
        );

        // Another subscription logged in under the same label.
        let mut auth = crate::auth::claude::load_auth_file().unwrap();
        let account = auth
            .anthropic_accounts
            .iter_mut()
            .find(|account| account.label == otter)
            .unwrap();
        account.email = Some("new-subscription@example.com".to_string());
        account.access = "sk-ant-oat01-NEWLOGIN".to_string();
        account.refresh = "refresh-newlogin".to_string();
        crate::auth::claude::save_auth_file(&auth).unwrap();
        assert_eq!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::Claude,
                &otter
            ),
            None,
            "a new login under the label must not inherit the old exhaustion"
        );
        assert_eq!(
            crate::provider::account_failover::account_resets_at(
                AccountProviderKind::Claude,
                &otter
            ),
            None
        );
    });
}

// ---------------------------------------------------------------------------
// No loops: failover never cycles through accounts that are all out of usage.
// ---------------------------------------------------------------------------

fn claude_all_limited(world: &FakeAccountWorld, resets: &[i64]) {
    for (label, resets_at) in ["claude-otter", "claude-fox", "claude-panda"]
        .into_iter()
        .zip(resets)
    {
        world.set(
            label,
            FakeAccountBehavior::InStreamUsageLimit {
                resets_at: *resets_at,
            },
        );
    }
}

/// Guard 1: one pass per call. With 3 accounts all out, exactly 3 requests,
/// then the earliest-reset error. Cross-provider fallback (a configured
/// OpenAI slot) must not re-enter same-provider failover.
#[test]
fn account_failover_all_limited_turn_tries_each_account_once() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let now = chrono::Utc::now().timestamp();
        claude_all_limited(&world, &[now + 3 * 3600, now + 3600, now + 2 * 3600]);
        let a = account_session(&world, "A", ActiveProvider::Claude, true);
        let rt = enter_test_runtime();
        let err = complete_text(&rt, &a).expect_err("all out");
        assert!(
            err.to_string()
                .contains("All 3 Claude accounts are out of usage. First reset: claude-fox"),
            "{err:#}"
        );
        assert_eq!(world.requests().len(), 3, "{:?}", world.requests());
        assert_eq!(
            world.labels_for("A"),
            ["claude-otter", "claude-fox", "claude-panda"]
        );
        // Some pre-marked: fewer requests, never more than the stored count.
        reset_account_failover_globals();
        crate::provider::account_failover::record_account_exhausted(
            AccountProviderKind::Claude,
            "claude-fox",
            Some(now + 3600),
        );
        let b = account_session(&world, "B", ActiveProvider::Claude, true);
        let _ = complete_text(&rt, &b).expect_err("all out");
        assert_eq!(world.labels_for("B"), ["claude-otter", "claude-panda"]);
    });
}

/// Guard 2: once every account is marked out, the next turn sends nothing
/// until the earliest reset and fails with the same earliest-reset message.
#[test]
fn account_failover_next_turn_after_all_limited_sends_no_requests() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        let world = Arc::new(FakeAccountWorld::default());
        let now = chrono::Utc::now().timestamp();
        claude_all_limited(&world, &[now + 3 * 3600, now + 3600, now + 2 * 3600]);
        let a = account_session(&world, "A", ActiveProvider::Claude, true);
        let rt = enter_test_runtime();
        let first = complete_text(&rt, &a).expect_err("all out");
        assert_eq!(world.requests().len(), 3);
        for turn in 0..3 {
            let err = complete_text(&rt, &a).expect_err("still all out");
            assert!(
                err.to_string()
                    .contains("All 3 Claude accounts are out of usage. First reset: claude-fox"),
                "turn {turn}: {err:#}"
            );
            assert_eq!(world.requests().len(), 3, "turn {turn} sent a request");
        }
        // Another window on the same accounts sends nothing either.
        let b = account_session(&world, "B", ActiveProvider::Claude, true);
        let _ = complete_text(&rt, &b).expect_err("all out");
        assert!(
            world.labels_for("B").is_empty(),
            "{:?}",
            world.labels_for("B")
        );
        drop(first);
    });
}

/// Guard 3: a usage-limit 429 without reset headers keeps the account out
/// for UNKNOWN_RESET_EXHAUSTION_SECS, so later turns do not hammer it.
#[test]
fn account_failover_unknown_reset_not_retried_within_window() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let world = Arc::new(FakeAccountWorld::default());
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimitNoReset,
        );
        world.set("claude-fox", FakeAccountBehavior::InStreamUsageLimitNoReset);
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        let rt = enter_test_runtime();
        let _ = complete_text(&rt, &a).expect_err("both out");
        assert_eq!(world.requests().len(), 2);
        let until = crate::provider::account_failover::account_exhausted(
            AccountProviderKind::Claude,
            "claude-otter",
        )
        .expect("marked");
        let window = crate::provider::account_failover::UNKNOWN_RESET_EXHAUSTION_SECS;
        let now = chrono::Utc::now().timestamp();
        assert!(
            until >= now + window - 5 && until <= now + window,
            "{until}"
        );
        for _ in 0..3 {
            let _ = complete_text(&rt, &a).expect_err("still out");
        }
        assert_eq!(world.requests().len(), 2, "{:?}", world.requests());
    });
}

/// Guard 5: return home only after the recorded reset passed, at most once
/// per reset. Home still limited after returning: record it, move away once,
/// and do not bounce back each turn.
#[test]
fn account_failover_return_home_still_limited_does_not_bounce() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let world = Arc::new(FakeAccountWorld::default());
        let rt = enter_test_runtime();
        let soon = chrono::Utc::now().timestamp() + 2;
        world.set(
            "claude-otter",
            FakeAccountBehavior::InStreamUsageLimit { resets_at: soon },
        );
        let a = account_session(&world, "A", ActiveProvider::Claude, false);
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");
        assert!(
            a.return_account_home_if_reset().is_empty(),
            "not before the reset"
        );

        std::thread::sleep(std::time::Duration::from_millis(2_200));
        // The provider still reports the old (now past) reset time.
        assert_eq!(
            a.return_account_home_if_reset(),
            vec![AccountProviderKind::Claude]
        );
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");
        assert_eq!(
            world.labels_for("A"),
            ["claude-otter", "claude-fox", "claude-otter", "claude-fox"],
            "home tried once after its reset, then one move away"
        );
        assert!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::Claude,
                "claude-otter"
            )
            .is_some(),
            "a past reset time must not clear the new mark at once"
        );
        for _ in 0..3 {
            assert!(a.return_account_home_if_reset().is_empty(), "no bounce");
            assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-fox");
        }
        assert_eq!(
            world
                .labels_for("A")
                .iter()
                .filter(|l| *l == "claude-otter")
                .count(),
            2,
            "otter got no more requests: {:?}",
            world.labels_for("A")
        );

        // A new reset time passes: return home once more.
        crate::provider::account_failover::record_account_exhausted(
            AccountProviderKind::Claude,
            "claude-otter",
            Some(chrono::Utc::now().timestamp() + 1),
        );
        world.set("claude-otter", FakeAccountBehavior::Ok);
        std::thread::sleep(std::time::Duration::from_millis(1_200));
        assert_eq!(
            a.return_account_home_if_reset(),
            vec![AccountProviderKind::Claude]
        );
        assert_eq!(complete_text(&rt, &a).unwrap(), "hi from claude-otter");
    });
}
