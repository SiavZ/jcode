// Purpose: Check systemd and caffeinate arguments, refresh timing, retry backoff and Windows guard lifetime.
// Invariants: Request system sleep inhibition without display assertions and release the old helper only after handover.
// Outbound module/file tree:
// crates/jcode-base/src/power_inhibit/tests.rs
// ├── crates/jcode-base/src/power_inhibit.rs
// ├── crates/jcode-base/src/power_inhibit/windows.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: windows_sys [test]
use super::{INHIBIT_TTL, InhibitPlatform, should_refresh};
use std::time::{Duration, Instant};

fn command_name(command: &std::process::Command) -> String {
    command.get_program().to_string_lossy().to_string()
}

fn command_args(command: &std::process::Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>()
}

#[test]
fn availability_requires_no_legacy_disable_and_supported_platform() {
    assert!(super::power_inhibit_available(
        false,
        Some(InhibitPlatform::LinuxSystemd),
    ));
    // Legacy env escape hatch wins.
    assert!(!super::power_inhibit_available(
        true,
        Some(InhibitPlatform::LinuxSystemd),
    ));
    // Unsupported platform.
    assert!(!super::power_inhibit_available(false, None));
    assert!(super::power_inhibit_available(
        false,
        Some(InhibitPlatform::WindowsExecutionState),
    ));
}

#[test]
fn linux_inhibitor_blocks_sleep_and_lid_switch_with_bounded_ttl() {
    let command = super::build_inhibit_command(InhibitPlatform::LinuxSystemd, INHIBIT_TTL);
    let args = command_args(&command);

    assert_eq!(command_name(&command), "systemd-inhibit");
    assert!(args.contains(&"--what=sleep:handle-lid-switch".to_string()));
    assert!(args.contains(&"--who=jcode".to_string()));
    assert!(args.contains(&"--mode=block".to_string()));
    assert!(args.contains(&"--no-ask-password".to_string()));
    assert!(args.contains(&"sleep".to_string()));
    // Bounded TTL (not "infinity") so orphaned locks self-heal.
    assert!(args.contains(&INHIBIT_TTL.as_secs().to_string()));
    assert!(!args.contains(&"infinity".to_string()));
}

#[cfg(unix)]
#[test]
fn failed_linux_inhibitor_backs_off_instead_of_disabling_forever() {
    let mut child = jcode_env::command("sh")
        .args(["-c", "exit 1"])
        .spawn()
        .expect("spawn failed inhibitor helper");
    assert!(!child.wait().expect("wait for failed helper").success());

    let mut inhibitor = super::PowerInhibitor {
        handle: Some(super::InhibitHandle::Child(child)),
        acquired_at: Some(Instant::now()),
        retiring: None,
        platform: Some(InhibitPlatform::LinuxSystemd),
        available: true,
        retry_at: None,
        retry_backoff: super::INITIAL_RETRY_BACKOFF,
    };

    inhibitor.set_active(true);

    // A failure after suspend/resume must not kill lid blocking for the
    // rest of the daemon's life.
    assert!(inhibitor.is_available());
    assert!(inhibitor.handle.is_none());
    assert!(inhibitor.retry_at.is_some());
    assert_eq!(inhibitor.retry_backoff, super::INITIAL_RETRY_BACKOFF * 2);

    // Still inside the backoff window: no respawn yet.
    inhibitor.set_active(true);
    assert!(inhibitor.handle.is_none());
}

#[cfg(unix)]
#[test]
fn refresh_keeps_previous_helper_alive_until_successor_registers() {
    let old = jcode_env::command("sleep")
        .arg("30")
        .spawn()
        .expect("spawn stand-in helper");
    let old_pid = old.id();
    let mut inhibitor = super::PowerInhibitor {
        handle: Some(super::InhibitHandle::Child(old)),
        // Old enough that a refresh is due.
        acquired_at: Some(Instant::now() - super::INHIBIT_REFRESH_AFTER),
        retiring: None,
        // Mac platform so the respawn uses a harmless command in tests on
        // Linux (`caffeinate` is missing there, which simply fails spawn).
        platform: Some(InhibitPlatform::MacosCaffeinate),
        available: true,
        retry_at: None,
        retry_backoff: super::INITIAL_RETRY_BACKOFF,
    };

    inhibitor.set_active(true);

    // Whatever happened to the successor, the old lock must not have been
    // dropped first if the successor spawned. If spawn failed (no
    // caffeinate), the old helper is still parked as retiring until release.
    let retiring_pid = match inhibitor.retiring.as_ref() {
        Some(super::InhibitHandle::Child(child)) => Some(child.id()),
        _ => None,
    };
    assert_eq!(retiring_pid, Some(old_pid));
    inhibitor.release();
    assert!(inhibitor.retiring.is_none());
}

#[test]
fn macos_inhibitor_prevents_system_sleep_without_display_assertion() {
    let command = super::build_inhibit_command(InhibitPlatform::MacosCaffeinate, INHIBIT_TTL);
    let args = command_args(&command);

    assert_eq!(command_name(&command), "caffeinate");
    assert!(args.contains(&"-i".to_string()));
    assert!(args.contains(&"-s".to_string()));
    assert!(!args.contains(&"-d".to_string()));
    assert!(args.contains(&"-t".to_string()));
    assert!(args.contains(&INHIBIT_TTL.as_secs().to_string()));
}

#[test]
fn refresh_is_due_only_after_the_threshold_elapses() {
    let acquired = Instant::now();
    let refresh_after = Duration::from_secs(90);
    assert!(!should_refresh(
        acquired,
        acquired + Duration::from_secs(30),
        refresh_after
    ));
    assert!(!should_refresh(
        acquired,
        acquired + Duration::from_secs(89),
        refresh_after
    ));
    assert!(should_refresh(
        acquired,
        acquired + Duration::from_secs(90),
        refresh_after
    ));
    assert!(should_refresh(
        acquired,
        acquired + Duration::from_secs(120),
        refresh_after
    ));
}

#[test]
fn windows_guard_is_long_lived_instead_of_ttl_refreshed() {
    assert!(!InhibitPlatform::WindowsExecutionState.requires_refresh());
    assert!(InhibitPlatform::LinuxSystemd.requires_refresh());
    assert!(InhibitPlatform::MacosCaffeinate.requires_refresh());
}

#[cfg(windows)]
#[test]
fn windows_guard_prevents_idle_system_sleep_and_releases_cleanly() {
    use windows_sys::Win32::System::Power::{
        ES_AWAYMODE_REQUIRED, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    let flags = super::windows_execution_state_flags();
    assert_eq!(flags, ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
    assert_eq!(flags & ES_DISPLAY_REQUIRED, 0);
    assert_eq!(flags & ES_AWAYMODE_REQUIRED, 0);

    let mut guard = super::WindowsPowerGuard::acquire().expect("acquire Windows power guard");
    assert!(guard.is_running());
    guard.stop().expect("release Windows power guard");
    assert!(!guard.is_running());
}
