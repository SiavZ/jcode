// Purpose: Construct pipe-backed listeners, temporary registries and timed focus and chord scenarios.
// Invariants: Use private descriptors and synthetic events for key and focus assertions.
// Outbound module/file tree:
// crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
// ├── crates/jcode-sys/src/linux/evdev.rs
// ├── crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-sys/src/unix_io.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/global/hotkey/device.rs
// └── crates/jcode-voice/src/global/hotkey/polling.rs
use super::*;
use jcode_sys::evdev::Event as InputEvent;
pub(super) fn temp() -> PathBuf {
    std::env::temp_dir().join(format!(
        "jcode-voice-test-{}-{}-{}",
        std::process::id(),
        now().unwrap(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}
pub(super) fn fake_listener() -> (Listener, File, PathBuf) {
    let dir = temp();
    // Only a private anonymous pipe, no devices.
    let (read, write) = jcode_sys::pipe().unwrap();
    for fd in [&read, &write] {
        jcode_sys::set_nonblocking(fd).unwrap();
        jcode_sys::set_cloexec(fd, true).unwrap();
    }
    let (read, write) = (File::from(read), File::from(write));
    let mut listener = Listener {
        registration: Registration::new(dir.clone()).unwrap(),
        allowlist: Vec::new(),
        eligible: true,
        devices: BTreeMap::from([(
            PathBuf::from("fixture"),
            Device {
                file: read,
                decoder: Decoder::default(),
            },
        )]),
        capture: None,
        pending: None,
        adopt_until: None,
        fn_trigger: false,
        fn_key: KEY_FN,
        fn_hold: None,
        fn_last: None,
        fn_repeating: false,
        next_scan: Instant::now() + Duration::from_secs(1000),
        healthy: true,
        registration_ok: false,
    };
    listener.set_active(true);
    (listener, write, dir)
}
pub(super) fn send(file: &mut File, kind: u16, code: u16, value: i32) {
    let event = InputEvent {
        sec: 1,
        usec: 0,
        kind,
        code,
        value,
    };
    let bytes = &event.to_bytes();
    file.write_all(bytes).unwrap();
}
pub(super) fn fn_listener() -> (Listener, File, PathBuf) {
    let (mut listener, writer, dir) = fake_listener();
    // Not via set_fn_trigger: that reopens real devices.
    listener.fn_trigger = true;
    (listener, writer, dir)
}
/// Age an armed Fn press past the arming delay without sleeping.
pub(super) fn age_fn(listener: &mut Listener) {
    if let Some(FnHold::Armed(_, start)) = listener.fn_hold.as_mut() {
        *start = Instant::now() - FN_ARM;
    }
}

pub(super) fn capabilities() -> String {
    let mut words = [0usize; KEY_BYTES / size_of::<usize>()];
    for key in [F23, ASSISTANT] {
        words[key / usize::BITS as usize] |= 1 << (key % usize::BITS as usize);
    }
    words
        .iter()
        .rev()
        .map(|w| format!("{w:x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn check_device_paths() {
    for path in [
        "/dev/input/event3",
        "/dev/input/by-path/platform-i8042-serio-0-event-kbd",
        "/dev/input/by-id/usb-keyboard-event-kbd",
    ] {
        assert!(allowed_device_path(Path::new(path)));
    }
    for path in [
        "/dev/input/event",
        "/dev/input/mouse0",
        "/dev/input/by-path/../event3",
        "/dev/input/by-id/device",
        "event3",
    ] {
        assert!(!allowed_device_path(Path::new(path)));
    }
}

pub(super) fn adoption(held: bool) -> (Listener, File, PathBuf) {
    let (mut listener, mut writer, dir) = fake_listener();
    listener.capture = None;
    if held {
        send(&mut writer, 1, 42, 1);
        send(&mut writer, 1, 125, 1);
        // Lost to the opener's routing lock, still physically down.
        let routing = Lock::take(&dir.join("routing.lock")).unwrap();
        send(&mut writer, 1, F23 as u16, 1);
        assert!(listener.poll().is_empty());
        listener.pending = None;
        drop(routing);
    }
    (listener, writer, dir)
}

pub(super) fn brief_focus_visit() -> (PathBuf, Registration, Registration) {
    let dir = temp();
    let mut companion = Registration::new(dir.clone()).unwrap();
    let mut desktop = Registration::new(dir.clone()).unwrap();

    // Companion starts active on a CLI window.
    companion.update(Some(true), true).unwrap();
    assert!(companion.capture(now().unwrap()).unwrap().is_some());

    // Desktop briefly gains focus, then user switches back to CLI faster than
    // companion's poll interval so companion never observed inactive=false.
    desktop.update(Some(true), true).unwrap();
    desktop.update(Some(false), true).unwrap();
    assert!(
        companion.capture(now().unwrap()).unwrap().is_none(),
        "stale companion focus loses to desktop before confirmation"
    );
    (dir, companion, desktop)
}

pub(super) fn focus_during_query() -> (PathBuf, Registration, Registration, u64) {
    let dir = temp();
    let mut companion = Registration::new(dir.clone()).unwrap();
    let mut desktop = Registration::new(dir.clone()).unwrap();

    companion.update(Some(true), true).unwrap();
    // Companion records pre-query timestamp, then Desktop gains focus *after*
    // that timestamp while the Niri query was in flight.
    let observed_at = now().unwrap();
    std::thread::sleep(Duration::from_millis(2));
    desktop.update(Some(true), true).unwrap();
    (dir, companion, desktop, observed_at)
}

pub(super) fn check_fn_chords(listener: &mut Listener, writer: &mut File) {
    // Fn+F-key (brightness) before arming.
    send(writer, 1, KEY_FN as u16, 1);
    send(writer, 1, 225, 1);
    send(writer, 1, 225, 0);
    age_fn(listener);
    assert!(listener.poll().is_empty());
    send(writer, 1, KEY_FN as u16, 0);
    assert!(listener.poll().is_empty());
    // Fn while Ctrl is already down.
    send(writer, 1, 29, 1);
    send(writer, 1, KEY_FN as u16, 1);
    assert!(listener.poll().is_empty());
    age_fn(listener);
    assert!(listener.poll().is_empty());
    send(writer, 1, KEY_FN as u16, 0);
    send(writer, 1, 29, 0);
    assert!(listener.poll().is_empty());
}

pub(super) fn check_bare_trigger(listener: &mut Listener, writer: &mut File, rs: u16) {
    // Bare tap.
    send(writer, 1, rs, 1);
    send(writer, 1, rs, 0);
    assert_eq!(listener.poll(), vec![Edge::FnTap]);
    // Bare hold.
    send(writer, 1, rs, 1);
    assert!(listener.poll().is_empty());
    age_fn(listener);
    assert_eq!(listener.poll(), vec![Edge::FnPress]);
    send(writer, 1, rs, 0);
    assert_eq!(listener.poll(), vec![Edge::FnRelease]);
}
