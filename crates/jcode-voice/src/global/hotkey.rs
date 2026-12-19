// Purpose: Coordinate exclusive push-to-talk ownership across workspaces with timestamped registrations.
// Invariants: Validate device allowlists and private registry ownership and preserve the original press across focus changes.
// Outbound module/file tree:
// crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-sys/src/unix_io.rs
// ├── crates/jcode-voice/src/global/hotkey/device.rs
// ├── crates/jcode-voice/src/global/hotkey/polling.rs
// ├── crates/jcode-voice/src/global/hotkey/tests.rs
// └── external: libc [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-companion/src/voice.rs
// ├── crates/jcode-voice/src/global.rs
// ├── crates/jcode-voice/src/global/hotkey/polling.rs
// ├── crates/jcode-voice/src/global/hotkey/tests.rs
// └── crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
//! Linux-only, polling global Copilot hold listener. One Listener per workspace.
//! No threads, grabs, key logging, or ordinary-key reads. The caller must keep
//! polling (25–50 ms), including while unfocused, set_eligible for chat/modal
//! eligibility, and call set_active on focus
//! changes. A newly focused workspace wins the next press, not an existing hold.
//! Linux always delivers EV_SYN framing despite masks. SYN_REPORT is ignored,
//! SYN_DROPPED fails closed. No ordinary EV_KEY events are read.
//! `new(&[PathBuf])` accepts an explicit event-device allowlist and registers only. The first `poll` discovers/opens eligible devices.
//!
//! Optional Fn trigger (`set_fn_trigger`): a bare hold of `KEY_FN` emits
//! `FnPress`/`FnRelease`, independent of focus routing. To tell a deliberate
//! hold from Fn+key shortcuts, non-text function, media, and navigation keys
//! are also selected, only as a "chord happened" signal. Their identities are
//! never stored, logged, or reported. Text keys are never read for Fn.
//! With a modifier trigger (`set_fn_trigger_key`, e.g. Right Shift) every key
//! is selected, but only as the same anonymous "chord happened" bit.
#![cfg(target_os = "linux")]

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

mod device;
mod polling;
use device::{Device, allowed_device_path};
pub use device::{Edge, KEY_FN, KEY_RIGHTSHIFT};
/// A bare Fn hold becomes a recording only after this long without a chord.
/// Firmware fake-shift codes and Fn shortcuts arrive well within it.
const FN_ARM: Duration = Duration::from_millis(180);
/// Typematic repeat is ~30 ms apart. A repeat after this much silence is a
/// new physical press of a key the kernel never saw released.
const FN_STUCK_GAP: Duration = Duration::from_millis(1000);
/// Once an Fn hold autorepeats, this much silence means it was released.
const FN_REPEAT_LOST: Duration = Duration::from_millis(400);
const TTL: u64 = 3_000_000_000;
const RETRY: Duration = Duration::from_secs(2);
const DEADLINE: Duration = Duration::from_secs(120);
static NEXT: AtomicU64 = AtomicU64::new(0);

/// Bare-Fn hold state machine. Lives beside the routed Copilot capture.
#[derive(Debug)]
enum FnHold {
    /// Down, waiting out `FN_ARM` for a chord.
    Armed(PathBuf, Instant),
    /// `FnPress` emitted.
    Held(PathBuf, Instant),
    /// A chord or modifier spoiled this press. Wait for key-up.
    Spoiled(PathBuf),
}
impl FnHold {
    fn path(&self) -> &Path {
        match self {
            Self::Armed(path, _) | Self::Held(path, _) | Self::Spoiled(path) => path,
        }
    }
}

/// How long a freshly spawned window waits to adopt the hold that opened it.
const ADOPT_WINDOW: Duration = Duration::from_secs(10);

/// Shared `CLOCK_BOOTTIME` timestamp in nanoseconds used by the global voice
/// routing registry.
pub fn monotonic_boottime_ns() -> io::Result<u64> {
    now()
}

fn now() -> io::Result<u64> {
    // BOOTTIME is shared across processes.
    let t = jcode_sys::boottime_clock()?;
    Ok(t.as_nanos().min(u64::MAX as u128) as u64)
}
fn private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
}
struct Lock(File);
impl Lock {
    fn take(path: &Path) -> io::Result<Self> {
        let f = private_file(path)?;
        // Never block the UI thread.
        jcode_sys::flock(&f, libc::LOCK_EX | libc::LOCK_NB)?;
        Ok(Self(f))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        // The persistent lock inode must never be unlinked.
        if let Err(error) = jcode_sys::flock(&self.0, libc::LOCK_UN) {
            jcode_base::logging::warn(&format!("Could not unlock voice hotkey file: {error}"));
        }
    }
}

struct Registration {
    dir: PathBuf,
    path: PathBuf,
    file: File,
    focus: u64,
    active: bool,
    published: Option<(u64, bool, u64)>,
}
impl Registration {
    fn new(dir: PathBuf) -> io::Result<Self> {
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let meta = fs::symlink_metadata(&dir)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != jcode_sys::geteuid() || meta.mode() & 0o777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe voice runtime directory",
            ));
        }
        let id = format!(
            "reg-{}-{}-{}",
            std::process::id(),
            now()?,
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = dir.join(id);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)?;
        Ok(Self {
            dir,
            path,
            file,
            focus: 0,
            active: false,
            published: None,
        })
    }
    fn write_registration(&mut self, stamp: u64, eligible: bool) -> io::Result<()> {
        let _guard = match Lock::take(&self.dir.join("routing.lock")) {
            Ok(guard) => guard,
            // Another host is routing a press. Preserve a live hold and retry
            // the heartbeat next poll rather than releasing on contention.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e),
        };
        self.file.seek(SeekFrom::Start(0))?;
        self.file.set_len(0)?;
        writeln!(self.file, "{} {} {}", self.focus, stamp, u8::from(eligible))?;
        self.published = Some((self.focus, eligible, stamp));
        Ok(())
    }
    fn update(&mut self, active: Option<bool>, eligible: bool) -> io::Result<()> {
        let stamp = now()?;
        if let Some(active) = active {
            if active && !self.active {
                self.focus = stamp;
            }
            self.active = active;
        }
        if self
            .published
            .is_some_and(|(focus, was_eligible, written)| {
                focus == self.focus
                    && was_eligible == eligible
                    && stamp.saturating_sub(written) < 500_000_000
            })
        {
            return Ok(());
        }
        self.write_registration(stamp, eligible)
    }
    fn confirm_active_at(
        &mut self,
        observed_at: u64,
        force_publish: bool,
        eligible: bool,
    ) -> io::Result<()> {
        let stamp = now()?;
        let was_active = self.active;
        self.active = true;
        let next_focus = self.focus.max(observed_at.min(stamp));
        let focus_changed = next_focus != self.focus;
        let heartbeat_due = self.published.is_none_or(|(_, was_eligible, written)| {
            was_eligible != eligible || stamp.saturating_sub(written) >= 500_000_000
        });
        if !was_active || (force_publish && focus_changed) || heartbeat_due {
            self.focus = next_focus;
            return self.write_registration(stamp, eligible);
        }
        Ok(())
    }
    fn capture(&self, event_stamp: u64) -> io::Result<Option<Lock>> {
        let _guard = Lock::take(&self.dir.join("routing.lock"))?;
        let stamp = now()?;
        let mut winner = None;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with("reg-") {
                continue;
            }
            let mut text = String::new();
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(entry.path());
            let Ok(file) = file else { continue };
            if file.take(128).read_to_string(&mut text).is_err() {
                continue;
            }
            let fields = match text
                .split_whitespace()
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
            {
                Ok(fields) => fields,
                Err(_) => {
                    eprintln!("global voice: ignoring malformed peer registration");
                    continue;
                }
            };
            if let [focus, heartbeat, 1] = fields.as_slice()
                && *focus > 0
                && *heartbeat <= stamp
                && stamp - heartbeat <= TTL
            {
                let candidate = (*focus, entry.path());
                if winner.as_ref().is_none_or(|w| candidate > *w) {
                    winner = Some(candidate);
                }
            }
        }
        if winner.is_some_and(|(_, path)| path == self.path) {
            match Lock::take(&self.dir.join("capture.lock")) {
                Ok(mut lock) => {
                    let mut previous = String::new();
                    (&lock.0).take(64).read_to_string(&mut previous)?;
                    if previous
                        .trim()
                        .parse::<u64>()
                        .is_ok_and(|p| event_stamp <= p)
                    {
                        return Ok(None);
                    }
                    lock.0.seek(SeekFrom::Start(0))?;
                    lock.0.set_len(0)?;
                    writeln!(lock.0, "{event_stamp}")?;
                    Ok(Some(lock))
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e),
            }
        } else {
            Ok(None)
        }
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("global voice: cannot remove registration: {error}");
        }
    }
}

pub struct Listener {
    registration: Registration,
    allowlist: Vec<PathBuf>,
    eligible: bool,
    devices: BTreeMap<PathBuf, Device>,
    /// A spawned window adopts its opener's hold without the routing lock,
    /// which the opening window still holds until key-up.
    capture: Option<(PathBuf, Instant, Option<Lock>)>,
    pending: Option<(PathBuf, u64, Edge)>,
    adopt_until: Option<Instant>,
    /// Opt-in bare-Fn hold trigger, independent of focus routing.
    fn_trigger: bool,
    /// Key code of the Jarvis trigger (`KEY_FN` by default).
    fn_key: usize,
    fn_hold: Option<FnHold>,
    /// Last KEY_FN event of any value, to spot a fresh press of a key the
    /// kernel still believes is down (it then arrives as a repeat).
    fn_last: Option<Instant>,
    /// The current Fn hold has autorepeated, so silence means key-up even if
    /// the firmware's break code is lost.
    fn_repeating: bool,
    next_scan: Instant,
    healthy: bool,
    registration_ok: bool,
}
impl Listener {
    pub fn new(allowlist: &[PathBuf]) -> io::Result<Self> {
        for path in allowlist {
            if !allowed_device_path(path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected an explicit evdev event node or stable by-path/by-id keyboard path",
                ));
            }
        }
        let runtime = jcode_env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR missing"))?;
        let runtime = PathBuf::from(runtime);
        if !runtime.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "runtime path must be absolute",
            ));
        }
        let meta = fs::symlink_metadata(&runtime)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != jcode_sys::geteuid() || meta.mode() & 0o777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe XDG_RUNTIME_DIR",
            ));
        }
        Ok(Self {
            registration: Registration::new(runtime.join("jcode-global-voice-v1"))?,
            allowlist: allowlist.to_vec(),
            eligible: false,
            devices: BTreeMap::new(),
            capture: None,
            pending: None,
            adopt_until: None,
            fn_trigger: false,
            fn_key: KEY_FN,
            fn_hold: None,
            fn_last: None,
            fn_repeating: false,
            next_scan: Instant::now(),
            healthy: false,
            registration_ok: false,
        })
    }
    pub fn set_active(&mut self, active: bool) {
        self.registration_ok = self
            .registration
            .update(
                Some(active),
                self.eligible && self.healthy && !self.devices.is_empty(),
            )
            .is_ok();
    }
    /// Confirm active focus observed at `observed_at` (`CLOCK_BOOTTIME` ns,
    /// captured before querying the compositor).
    ///
    /// Polling observers (such as `jcode companion`) can miss a brief focus
    /// visit to another registrant between polls, leaving their edge-triggered
    /// focus timestamp permanently older than an unfocused peer until the user
    /// focuses away and back. Recording the pre-query observation timestamp
    /// lets the active target reclaim priority immediately on a compositor
    /// focus change (and on periodic heartbeats) while still letting any peer
    /// that gained focus *after* `observed_at` win immediately.
    pub fn confirm_active_at(&mut self, observed_at: u64, force_publish: bool) {
        self.registration_ok = self
            .registration
            .confirm_active_at(
                observed_at,
                force_publish,
                self.eligible && self.healthy && !self.devices.is_empty(),
            )
            .is_ok();
    }
    /// Call for a valid chat with no modal. Defaults false (explicit opt-in).
    /// Disabling eligibility cancels any hold on the next poll.
    pub fn set_eligible(&mut self, eligible: bool) {
        self.eligible = eligible;
        self.registration_ok = self
            .registration
            .update(
                None,
                self.eligible && self.healthy && !self.devices.is_empty(),
            )
            .is_ok();
    }
}

#[cfg(test)]
mod tests;
