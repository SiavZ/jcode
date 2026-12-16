//! Purpose: Check usage windows, pruning, quota pressure, token budgets, backoff and active-session pauses.
//! Invariants: User and ambient samples stay separate. Missing quota and zero remaining tokens select the maximum interval.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/scheduler_tests.rs
//! ├── crates/jcode-app-core/src/ambient/scheduler.rs
//! ├── external: chrono [test]
//! └── external: std [test]
use super::*;

fn make_record(source: UsageSource, tokens: u32, mins_ago: i64) -> UsageRecord {
    UsageRecord {
        timestamp: Utc::now() - ChronoDuration::minutes(mins_ago),
        source,
        tokens_input: tokens / 2,
        tokens_output: tokens / 2,
        provider: "test".to_string(),
    }
}

#[test]
fn test_usage_log_rate_per_minute() {
    let mut log = UsageLog {
        records: Vec::new(),
        path: PathBuf::from("/tmp/test_usage.json"),
        unsaved_count: 0,
    };

    // Add 3 user records in the last 30 minutes, 1000 tokens each.
    for i in 0..3 {
        log.records
            .push(make_record(UsageSource::User, 1000, i * 10));
    }

    let rate = log.user_rate_per_minute(Duration::from_secs(3600));
    // 3000 tokens over 60 minutes = 50 tokens/min
    assert!((rate - 50.0).abs() < 1.0, "got {}", rate);
}

#[test]
fn test_total_tokens_in_window() {
    let mut log = UsageLog {
        records: Vec::new(),
        path: PathBuf::from("/tmp/test_usage2.json"),
        unsaved_count: 0,
    };

    log.records.push(make_record(UsageSource::User, 500, 10));
    log.records.push(make_record(UsageSource::Ambient, 300, 5));
    log.records.push(make_record(UsageSource::User, 200, 2));

    let user_total = log.total_tokens_in_window(&UsageSource::User, Duration::from_secs(3600));
    assert_eq!(user_total, 700);

    let ambient_total =
        log.total_tokens_in_window(&UsageSource::Ambient, Duration::from_secs(3600));
    assert_eq!(ambient_total, 300);
}

#[test]
fn test_avg_tokens_per_ambient_cycle() {
    let mut log = UsageLog {
        records: Vec::new(),
        path: PathBuf::from("/tmp/test_usage3.json"),
        unsaved_count: 0,
    };

    // No ambient records => None.
    assert!(log.avg_tokens_per_ambient_cycle(5).is_none());

    log.records
        .push(make_record(UsageSource::Ambient, 1000, 30));
    log.records
        .push(make_record(UsageSource::Ambient, 2000, 20));
    log.records
        .push(make_record(UsageSource::Ambient, 3000, 10));

    let avg = log.avg_tokens_per_ambient_cycle(5).unwrap();
    assert!((avg - 2000.0).abs() < 1.0, "got {}", avg);
}

#[test]
fn cached_quota_pressure_adjusts_the_interval() {
    let scheduler = AdaptiveScheduler::new(AmbientSchedulerConfig::default());
    assert_eq!(scheduler.interval_for_usage(Some(0.0)).as_secs(), 300);
    assert_eq!(scheduler.interval_for_usage(Some(0.4)).as_secs(), 3750);
    assert_eq!(scheduler.interval_for_usage(Some(0.9)).as_secs(), 7200);
    assert_eq!(scheduler.interval_for_usage(None).as_secs(), 7200);
}

#[test]
fn test_scheduler_no_rate_limit_returns_max() {
    let config = AmbientSchedulerConfig {
        min_interval_minutes: 5,
        max_interval_minutes: 120,
        ..Default::default()
    };
    let scheduler = AdaptiveScheduler::new(config);
    let interval = scheduler.calculate_interval(None);
    assert_eq!(interval, Duration::from_secs(120 * 60));
}

#[test]
fn test_scheduler_no_remaining_tokens_returns_max() {
    let config = AmbientSchedulerConfig::default();
    let scheduler = AdaptiveScheduler::new(config);

    let info = RateLimitInfo {
        limit_tokens: Some(100_000),
        remaining_tokens: Some(0),
        limit_requests: None,
        remaining_requests: None,
        reset_at: Some(Utc::now() + ChronoDuration::hours(1)),
    };
    let interval = scheduler.calculate_interval(Some(&info));
    assert_eq!(interval, Duration::from_secs(120 * 60));
}

#[test]
fn test_scheduler_plenty_of_headroom() {
    let config = AmbientSchedulerConfig {
        min_interval_minutes: 5,
        max_interval_minutes: 120,
        user_budget_reserve: 0.8,
        ..Default::default()
    };
    let scheduler = AdaptiveScheduler::new(config);

    let info = RateLimitInfo {
        limit_tokens: Some(1_000_000),
        remaining_tokens: Some(500_000),
        limit_requests: None,
        remaining_requests: None,
        reset_at: Some(Utc::now() + ChronoDuration::hours(1)),
    };

    let interval = scheduler.calculate_interval(Some(&info));
    // With 500k remaining, 0 user rate, 20% for ambient = 100k budget.
    // Default 10k per cycle => 10 cycles in 60 min => 6 min per cycle.
    let mins = interval.as_secs() as f64 / 60.0;
    assert!(
        (5.0..=10.0).contains(&mins),
        "expected 5-10 min, got {:.1}",
        mins
    );
}

#[test]
fn test_backoff_doubles() {
    let config = AmbientSchedulerConfig {
        min_interval_minutes: 5,
        max_interval_minutes: 120,
        ..Default::default()
    };
    let mut scheduler = AdaptiveScheduler::new(config);

    let info = RateLimitInfo {
        limit_tokens: Some(1_000_000),
        remaining_tokens: Some(500_000),
        limit_requests: None,
        remaining_requests: None,
        reset_at: Some(Utc::now() + ChronoDuration::hours(1)),
    };

    let before = scheduler.calculate_interval(Some(&info));
    scheduler.on_rate_limit_hit();
    let after = scheduler.calculate_interval(Some(&info));

    // After one hit, interval should roughly double (clamped).
    assert!(
        after >= before,
        "after backoff should be >= before: {:?} vs {:?}",
        after,
        before
    );
}

#[test]
fn test_backoff_resets_on_success() {
    let config = AmbientSchedulerConfig::default();
    let mut scheduler = AdaptiveScheduler::new(config);

    scheduler.on_rate_limit_hit();
    scheduler.on_rate_limit_hit();
    assert!(scheduler.backoff_multiplier > 1);

    scheduler.on_successful_cycle();
    assert_eq!(scheduler.backoff_multiplier, 1);
}

#[test]
fn test_should_pause() {
    let config = AmbientSchedulerConfig {
        pause_on_active_session: true,
        ..Default::default()
    };
    let mut scheduler = AdaptiveScheduler::new(config);

    assert!(!scheduler.should_pause());
    scheduler.set_user_active(true);
    assert!(scheduler.should_pause());
    scheduler.set_user_active(false);
    assert!(!scheduler.should_pause());
}

#[test]
fn test_prune_removes_old_records() {
    let mut log = UsageLog {
        records: Vec::new(),
        path: PathBuf::from("/tmp/test_prune.json"),
        unsaved_count: 0,
    };

    // Record from 25 hours ago (should be pruned).
    log.records.push(UsageRecord {
        timestamp: Utc::now() - ChronoDuration::hours(25),
        source: UsageSource::User,
        tokens_input: 100,
        tokens_output: 100,
        provider: "test".to_string(),
    });

    // Recent record (should survive).
    log.records.push(make_record(UsageSource::User, 200, 5));

    log.prune();
    assert_eq!(log.records.len(), 1);
    assert_eq!(log.records[0].total_tokens(), 200);
}
