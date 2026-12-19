// Purpose: Validate input nodes, select event masks and decode Copilot press order and release state.
// Invariants: Avoid device grabs, suppress keys already held on open and resynchronize after dropped events.
// Outbound module/file tree:
// crates/jcode-voice/src/global/hotkey/device.rs
// ├── crates/jcode-sys/src/linux/evdev.rs
// ├── external: evdev [runtime]
// └── external: libc [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/global/hotkey/device.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/global/hotkey/polling.rs
// ├── crates/jcode-voice/src/global/hotkey/tests.rs
// └── crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io,
    os::unix::fs::{FileTypeExt, OpenOptionsExt},
    path::Path,
};
pub(super) const F23: usize = 193;
pub(super) const ASSISTANT: usize = 0x247;
pub(super) const KEYS: [usize; 10] = [F23, ASSISTANT, 42, 54, 125, 126, 29, 97, 56, 100];
pub const KEY_FN: usize = 464;
/// Right Shift, an alternative Jarvis trigger when Fn never reaches Linux.
pub const KEY_RIGHTSHIFT: usize = 54;
/// Modifiers (Shift, Meta, Ctrl, Alt) that make an Fn press a chord.
pub(super) const MODIFIERS: [usize; 8] = [42, 54, 125, 126, 29, 97, 56, 100];
/// Non-text keys that Fn combines with on laptops (F-row, media, navigation).
/// Read only to cancel an Fn hold, never identified or recorded.
pub(super) const CHORD_KEYS: [usize; 46] = [
    1, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, 98, 99, 102, 103, 104, 105, 106, 107, 108,
    109, 110, 111, 113, 114, 115, 119, 140, 148, 152, 163, 164, 165, 166, 210, 224, 225, 227, 228,
    229, 230, 236, 248, 431,
];
pub(super) const KEY_BYTES: usize = 96;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Press,
    Release,
    /// Abort without finalizing a transcript. Safety/failure, not physical key-up.
    Cancel,
    /// Shift+Copilot: open a new single-panel window that records this hold.
    /// Its physical key-up still arrives here as Release.
    Spawn,
    /// A spawned window opened after its Shift+Copilot hold already ended.
    /// Start a click-style recording instead of losing the request.
    Tap,
    /// Bare Fn held past the arming delay (only with `set_fn_trigger`).
    FnPress,
    /// Physical key-up of an Fn hold that produced `FnPress`.
    FnRelease,
    /// Abort an Fn hold: a chord key, modifier, or safety failure.
    FnCancel,
    /// Bare Fn tapped (released before the arming delay, no chord).
    FnTap,
}

use jcode_sys::evdev::Event as InputEvent;
fn bit(bits: &[u8], key: usize) -> bool {
    bits[key / 8] & (1 << (key % 8)) != 0
}
fn mask(file: &File, kind: u32, bits: &[u8]) -> io::Result<()> {
    jcode_sys::evdev::set_mask(file, kind, bits)
}
#[derive(Default)]
pub(super) struct Decoder {
    pub(super) down: BTreeSet<usize>,
    pub(super) suppressed: BTreeSet<usize>,
    pub(super) trigger: Option<usize>,
    /// Press order of the keys in `down`. Keys already held at open are 0.
    order: BTreeMap<usize, u64>,
    presses: u64,
}
impl Decoder {
    pub(super) fn snapshot(bits: &[u8; KEY_BYTES]) -> Self {
        let down: BTreeSet<_> = KEYS.into_iter().filter(|k| bit(bits, *k)).collect();
        let suppressed = down
            .iter()
            .copied()
            .filter(|k| *k == F23 || *k == ASSISTANT)
            .collect();
        Self {
            down,
            suppressed,
            trigger: None,
            order: BTreeMap::new(),
            presses: 0,
        }
    }
    /// Replace key state with the kernel's current view after dropped events.
    /// Returns whether the trigger key is still held.
    pub(super) fn resync(&mut self, held: &[u8; KEY_BYTES]) -> bool {
        self.down = KEYS.into_iter().filter(|k| bit(held, *k)).collect();
        let down = &self.down;
        self.order.retain(|key, _| down.contains(key));
        self.suppressed.retain(|key| down.contains(key));
        if self.trigger.is_some_and(|key| !self.down.contains(&key)) {
            self.trigger = None;
        }
        self.trigger.is_some()
    }
    fn pressed_at(&self, key: usize) -> Option<u64> {
        self.down
            .contains(&key)
            .then(|| self.order.get(&key).copied().unwrap_or(0))
    }
    /// The Copilot key synthesizes Meta, then Shift, then F23. A Shift the
    /// user was already holding therefore went down before that Meta (the
    /// kernel drops the synthetic duplicate). Right Shift is never synthetic.
    fn user_shift(&self) -> bool {
        if self.down.contains(&54) {
            return true;
        }
        let Some(shift) = self.pressed_at(42) else {
            return false;
        };
        [125, 126]
            .iter()
            .filter_map(|key| self.pressed_at(*key))
            .min()
            .is_none_or(|meta| shift < meta)
    }
    pub(super) fn event(&mut self, kind: u16, code: u16, value: i32) -> Option<Edge> {
        let key = usize::from(code);
        if kind != 1 || !KEYS.contains(&key) || !(0..=2).contains(&value) {
            return None;
        }
        if value == 2 {
            return None;
        }
        if value == 0 {
            self.down.remove(&key);
            self.order.remove(&key);
            self.suppressed.remove(&key);
            if self.trigger == Some(key) {
                self.trigger = None;
                return Some(Edge::Release);
            }
            return None;
        }
        if !self.down.insert(key) {
            return None;
        }
        self.presses += 1;
        self.order.insert(key, self.presses);
        if self.suppressed.contains(&key) || self.trigger.is_some() {
            return None;
        }
        let shift = self.down.contains(&42) || self.down.contains(&54);
        let meta = self.down.contains(&125) || self.down.contains(&126);
        let blocked = [29, 97, 56, 100].iter().any(|key| self.down.contains(key));
        if blocked {
            return None;
        }
        let edge = match key {
            // Bare Assistant, or its Super+Shift form, is the normal hold.
            ASSISTANT if shift == meta => Edge::Press,
            F23 if shift && meta && self.user_shift() => Edge::Spawn,
            F23 if shift && meta => Edge::Press,
            _ => return None,
        };
        self.trigger = Some(key);
        Some(edge)
    }
}
// sysfs prints native unsigned-long bitmap words, most significant first.
/// Keys that make a trigger press a chord. Fn only combines with non-text
/// keys. A modifier trigger such as Right Shift is used for capitals, so every
/// key counts, still only as an anonymous "another key was pressed" signal.
pub(super) fn chord_keys(trigger: usize) -> impl Iterator<Item = usize> {
    let all = trigger != KEY_FN;
    (1..KEY_BYTES * 8).filter(move |key| {
        *key != trigger
            && (CHORD_KEYS.contains(key) || (all && *key < KEY_FN && !KEYS.contains(key)))
    })
}
pub(super) fn advertised(text: &str, key: usize) -> io::Result<bool> {
    let words = text
        .split_whitespace()
        .rev()
        .map(|s| usize::from_str_radix(s, 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid capability bitmap"))?;
    Ok(words
        .get(key / usize::BITS as usize)
        .is_some_and(|w| w & (1usize << (key % usize::BITS as usize)) != 0))
}

pub(super) struct Device {
    pub(super) file: File,
    pub(super) decoder: Decoder,
}
impl Device {
    pub(super) fn open(path: &Path, fn_trigger: Option<usize>) -> io::Result<Option<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(path)?;
        if !file.metadata()?.file_type().is_char_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "keyboard must be a character device",
            ));
        }
        let mut keys = [0u8; KEY_BYTES];
        jcode_sys::evdev::get_bits(&file, 1, &mut keys)?; // EVIOCGBIT(EV_KEY)
        if !bit(&keys, F23)
            && !bit(&keys, ASSISTANT)
            && !fn_trigger.is_some_and(|key| bit(&keys, key))
        {
            return Ok(None);
        }
        let mut selected = [0u8; KEY_BYTES];
        for key in KEYS {
            selected[key / 8] |= 1 << (key % 8);
        }
        if let Some(trigger) = fn_trigger {
            for key in chord_keys(trigger).chain([trigger]) {
                selected[key / 8] |= 1 << (key % 8);
            }
        }
        // Set all per-type masks, including the event-type mask (type zero).
        // EV_SYN is special in evdev. Only SYN_DROPPED is acted upon.
        mask(&file, 1, &selected)?;
        for kind in 2..=0x1f {
            mask(&file, kind, &[0; KEY_BYTES])?;
        }
        mask(&file, 0, &[0b10, 0, 0, 0, 0, 0, 0, 0])?;
        // evdev starts on REALTIME. Changing clocks discards any events queued
        // between open and mask installation, before our first read.
        jcode_sys::evdev::set_clock(&file, libc::CLOCK_REALTIME)?;
        jcode_sys::evdev::set_clock(&file, libc::CLOCK_MONOTONIC)?;
        let mut held = [0u8; KEY_BYTES];
        jcode_sys::evdev::get_key_state(&file, &mut held)?;
        Ok(Some(Self {
            file,
            decoder: Decoder::snapshot(&held),
        }))
    }
    /// After SYN_DROPPED, discard the stale queue and re-read which keys are
    /// down (EVIOCGKEY). Returns whether the trigger key and Fn are still held.
    pub(super) fn resync(&mut self, fn_key: usize) -> io::Result<(bool, bool)> {
        while let Some(event) = self.read_raw()? {
            if event.kind == 0 && event.code == 0 {
                break;
            }
        }
        let mut held = [0u8; KEY_BYTES];
        jcode_sys::evdev::get_key_state(&self.file, &mut held)?;
        Ok((self.decoder.resync(&held), bit(&held, fn_key)))
    }
    pub(super) fn read(&mut self) -> io::Result<Option<InputEvent>> {
        self.read_raw()
    }
    fn read_raw(&mut self) -> io::Result<Option<InputEvent>> {
        jcode_sys::evdev::read_event(&self.file).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                io::Error::new(io::ErrorKind::UnexpectedEof, "input disconnected")
            } else {
                error
            }
        })
    }
}

pub(super) fn event_node(path: &Path) -> bool {
    path.parent() == Some(Path::new("/dev/input"))
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("event"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn allowed_device_path(path: &Path) -> bool {
    event_node(path)
        || (matches!(
            path.parent().and_then(Path::to_str),
            Some("/dev/input/by-path" | "/dev/input/by-id")
        ) && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with("-event-kbd")))
}
