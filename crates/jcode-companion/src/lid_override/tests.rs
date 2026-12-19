// Purpose: Simulate ownership, crash recovery and failed lid changes with an in-memory backend.
// Invariants: Keep live owners intact and check saved settings, platform parsing and journal round trips.
// Outbound module/file tree:
// crates/jcode-companion/src/lid_override/tests.rs
// ├── crates/jcode-companion/src/lid_override.rs
// ├── crates/jcode-companion/src/lid_override/backend.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::backend::{format_guid, parse_guid, parse_pmset_sleep_disabled};
use super::*;
use std::sync::{Arc, Mutex};

/// In-memory stand-in for the OS setting.
#[derive(Clone)]
struct Fake {
    value: Arc<Mutex<u32>>,
    fail_block: bool,
}

impl LidBackend for Fake {
    fn snapshot(&self) -> io::Result<LidSnapshot> {
        Ok(LidSnapshot::Fake {
            value: *self.value.lock().unwrap(),
        })
    }
    fn block(&self, _: &LidSnapshot) -> io::Result<()> {
        if self.fail_block {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
        }
        *self.value.lock().unwrap() = 0;
        Ok(())
    }
    fn restore(&self, original: &LidSnapshot) -> io::Result<()> {
        let LidSnapshot::Fake { value } = original else {
            panic!("wrong snapshot");
        };
        *self.value.lock().unwrap() = *value;
        Ok(())
    }
}

const USER_SETTING: u32 = 1; // e.g. "Sleep"

fn fake(fail_block: bool) -> (Fake, Arc<Mutex<u32>>) {
    let value = Arc::new(Mutex::new(USER_SETTING));
    (
        Fake {
            value: Arc::clone(&value),
            fail_block,
        },
        value,
    )
}

fn alive(pid: u32) -> bool {
    pid < 1000
}

fn make(backend: Fake, path: &Path, pid: u32) -> LidOverride {
    LidOverride::new(Box::new(backend), path.to_path_buf(), pid, alive)
}

#[test]
fn engages_then_restores_original_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);
    let mut lid = make(backend, &path, 10);

    lid.set_active(true);
    assert!(lid.is_engaged());
    assert_eq!(*value.lock().unwrap(), 0);
    assert!(path.exists(), "journal must exist while engaged");

    lid.set_active(false);
    assert!(!lid.is_engaged());
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
    assert!(!path.exists());
}

#[test]
fn drop_restores_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);
    {
        let mut lid = make(backend, &path, 10);
        lid.set_active(true);
    }
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
    assert!(!path.exists());
}

#[test]
fn crashed_owner_is_recovered_by_next_process() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);

    let mut crashed = make(backend.clone(), &path, 5000); // pid 5000 is "dead"
    crashed.set_active(true);
    std::mem::forget(crashed); // simulate kill -9: no Drop, no restore
    assert_eq!(*value.lock().unwrap(), 0);

    // An idle daemon tick repairs it.
    let mut next = make(backend, &path, 20);
    next.set_active(false);
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
    assert!(!path.exists());
}

#[test]
fn crashed_owner_originals_are_kept_when_next_process_engages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);

    let mut crashed = make(backend.clone(), &path, 5000);
    crashed.set_active(true);
    std::mem::forget(crashed);

    let mut next = make(backend, &path, 20);
    next.set_active(true);
    assert!(next.is_engaged());
    next.set_active(false);
    // Must be the user's value, not the "blocked" value the crash left.
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
}

#[test]
fn live_foreign_owner_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);

    let mut owner = make(backend.clone(), &path, 10);
    owner.set_active(true);

    let mut other = make(backend, &path, 11);
    other.set_active(true);
    assert!(!other.is_engaged());
    other.set_active(false);
    assert_eq!(
        *value.lock().unwrap(),
        0,
        "other must not undo owner's override"
    );
    assert!(path.exists());

    owner.set_active(false);
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
}

#[test]
fn reexec_with_same_pid_reuses_saved_originals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(false);

    let mut before = make(backend.clone(), &path, 10);
    before.set_active(true);
    std::mem::forget(before); // execv replaces the image without Drop

    let mut after = make(backend, &path, 10);
    after.set_active(true);
    assert!(after.is_engaged());
    after.set_active(false);
    assert_eq!(*value.lock().unwrap(), USER_SETTING);
    assert!(!path.exists());
}

#[test]
fn failed_block_rolls_back_and_stops_retrying_until_idle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let (backend, value) = fake(true);
    let mut lid = make(backend, &path, 10);

    lid.set_active(true);
    assert!(!lid.is_engaged());
    assert!(lid.disabled);
    assert!(!path.exists());
    assert_eq!(*value.lock().unwrap(), USER_SETTING);

    lid.set_active(false);
    assert!(!lid.disabled, "idle resets the retry latch");
}

#[test]
fn pmset_output_parsing() {
    let on = "System-wide power settings:\n SleepDisabled\t\t1\nCurrently in use:\n sleep 1\n";
    let off = "System-wide power settings:\n SleepDisabled\t\t0\n";
    assert!(parse_pmset_sleep_disabled(on));
    assert!(!parse_pmset_sleep_disabled(off));
    assert!(!parse_pmset_sleep_disabled("Currently in use:\n sleep 1\n"));
}

#[test]
fn guid_round_trips() {
    let text = "381b4222-f694-41f0-9685-ff5bb260df2e"; // Balanced plan
    let (d1, d2, d3, d4) = parse_guid(text).unwrap();
    assert_eq!(d1, 0x381b4222);
    assert_eq!(d2, 0xf694);
    assert_eq!(d3, 0x41f0);
    assert_eq!(format_guid(d1, d2, d3, d4), text);
    assert!(parse_guid("nope").is_none());
}

#[test]
fn snapshot_journal_format_is_stable() {
    let journal = Journal {
        owner_pid: 42,
        snapshot: LidSnapshot::Windows {
            scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
            ac_lid_action: 1,
            dc_lid_action: 1,
        },
    };
    let json = serde_json::to_string(&journal).unwrap();
    assert!(json.contains("\"platform\":\"windows\""));
    let back: Journal = serde_json::from_str(&json).unwrap();
    assert_eq!(back.snapshot, journal.snapshot);
}
