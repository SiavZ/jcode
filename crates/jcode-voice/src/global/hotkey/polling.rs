// Purpose: Discover allowlisted keyboards and advance Copilot and optional bare-key hold state on each poll.
// Invariants: Cancel ambiguous or stale holds and treat chord activity only as a disqualifying signal.
// Outbound module/file tree:
// crates/jcode-voice/src/global/hotkey/polling.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/global/hotkey/device.rs
// └── external: sysfs [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/global/hotkey/polling.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/global/hotkey/tests.rs
// └── crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
use super::*;
use device::{ASSISTANT, CHORD_KEYS, F23, KEYS, MODIFIERS, advertised, event_node};
use std::{collections::BTreeSet, os::unix::fs::FileTypeExt};
impl Listener {
    /// Also report bare Fn holds as `FnPress`/`FnRelease`. Off by default.
    /// Fn edges do not use the focus registry or eligibility: the caller
    /// decides where they go. Devices reopen on the next poll.
    pub fn set_fn_trigger(&mut self, enabled: bool) {
        self.set_fn_trigger_key(enabled, KEY_FN);
    }
    /// Like `set_fn_trigger`, with another bare key (e.g. `KEY_RIGHTSHIFT`)
    /// standing in for Fn. Tap/hold/chord semantics are identical.
    pub fn set_fn_trigger_key(&mut self, enabled: bool, key: usize) {
        if self.fn_trigger != enabled || self.fn_key != key {
            self.fn_trigger = enabled;
            self.fn_key = key;
            self.fn_hold = None;
            self.devices.clear();
            self.next_scan = Instant::now();
        }
    }
    /// Track Fn and chord keys. Returns true if the event was Fn-only input
    /// that the Copilot decoder must not see.
    fn fn_event(
        &mut self,
        path: &Path,
        kind: u16,
        code: u16,
        value: i32,
        edges: &mut Vec<Edge>,
    ) -> bool {
        if !self.fn_trigger || kind != 1 {
            return false;
        }
        let key = usize::from(code);
        let on_path = self
            .fn_hold
            .as_ref()
            .is_some_and(|hold| hold.path() == path);
        if key == self.fn_key {
            let silent = self.fn_last.is_none_or(|at| at.elapsed() >= FN_STUCK_GAP);
            self.fn_last = Some(Instant::now());
            let idle = match &self.fn_hold {
                None => true,
                Some(FnHold::Spoiled(spoiled)) => spoiled == path,
                Some(_) => false,
            };
            // A press, or a repeat after silence: the kernel can believe Fn
            // is still down (firmware fake-shift codes that never released),
            // so the next physical press only arrives as autorepeat.
            if (value == 1 && self.fn_hold.is_none()) || (value == 2 && idle && silent) {
                let chorded = self.devices.get(path).is_some_and(|device| {
                    MODIFIERS
                        .iter()
                        .any(|key| *key != self.fn_key && device.decoder.down.contains(key))
                });
                self.fn_repeating = false;
                self.fn_hold = Some(if chorded {
                    FnHold::Spoiled(path.to_path_buf())
                } else {
                    FnHold::Armed(path.to_path_buf(), Instant::now())
                });
            } else if value == 0 && on_path {
                match self.fn_hold.take() {
                    Some(FnHold::Held(..)) => edges.push(Edge::FnRelease),
                    Some(FnHold::Armed(..)) => edges.push(Edge::FnTap),
                    _ => {}
                }
            } else if value == 2 && on_path {
                self.fn_repeating = true;
            }
            // A modifier trigger stays visible to the Copilot decoder, so
            // Right Shift+Copilot still opens a window.
            return !KEYS.contains(&key);
        }
        // Any other selected key pressed during the hold makes it a chord.
        // Only that fact is kept, never which key.
        if value == 1 && on_path {
            self.spoil_fn(edges);
        }
        self.fn_key == KEY_FN && CHORD_KEYS.contains(&key)
    }
    fn spoil_fn(&mut self, edges: &mut Vec<Edge>) {
        if let Some(hold) = self.fn_hold.take() {
            if let FnHold::Held(_, start) = &hold {
                // Never log which key: only that the hold became a chord.
                eprintln!(
                    "global voice: Fn hold cancel after {:.1}s: another key was pressed",
                    start.elapsed().as_secs_f32()
                );
                edges.push(Edge::FnCancel);
            }
            self.fn_hold = Some(FnHold::Spoiled(hold.path().to_path_buf()));
        }
    }
    fn fn_tick(&mut self, edges: &mut Vec<Edge>) {
        match &self.fn_hold {
            // Repeats stopped before arming with no key-up seen: a short tap.
            Some(FnHold::Armed(..))
                if self.fn_repeating
                    && self
                        .fn_last
                        .is_some_and(|at| at.elapsed() >= FN_REPEAT_LOST) =>
            {
                self.fn_hold = None;
                edges.push(Edge::FnTap);
            }
            Some(FnHold::Armed(path, start)) if start.elapsed() >= FN_ARM => {
                self.fn_hold = Some(FnHold::Held(path.clone(), Instant::now()));
                edges.push(Edge::FnPress);
            }
            Some(FnHold::Held(path, start)) => {
                if !self.devices.contains_key(path) {
                    self.fn_cancel("Fn keyboard disappeared", edges);
                } else if start.elapsed() >= DEADLINE {
                    self.fn_cancel("Fn hold exceeded the 120s deadline", edges);
                } else if self.fn_repeating
                    && self
                        .fn_last
                        .is_some_and(|at| at.elapsed() >= FN_REPEAT_LOST)
                {
                    // Repeats stopped without a key-up event: released.
                    self.fn_hold = None;
                    edges.push(Edge::FnRelease);
                }
            }
            Some(hold) if !self.devices.contains_key(hold.path()) => self.fn_hold = None,
            _ => {}
        }
    }
    fn fn_cancel(&mut self, reason: &str, edges: &mut Vec<Edge>) {
        if let Some(FnHold::Held(_, start)) = self.fn_hold.take() {
            eprintln!(
                "global voice: Fn hold cancel after {:.1}s: {reason}",
                start.elapsed().as_secs_f32()
            );
            edges.push(Edge::FnCancel);
        }
    }
    /// Treat a Copilot key that is already down as this window's own hold.
    /// Used once by a window that Shift+Copilot just opened.
    pub fn adopt_held_key(&mut self) {
        self.adopt_until = Some(Instant::now() + ADOPT_WINDOW);
    }
    fn adopt(&mut self, edges: &mut Vec<Edge>) {
        let Some(until) = self.adopt_until else {
            return;
        };
        if Instant::now() >= until {
            self.adopt_until = None;
            return;
        }
        if self.capture.is_some() || !self.ready() {
            return;
        }
        self.adopt_until = None;
        let held = self.devices.iter_mut().find_map(|(path, device)| {
            let key = [F23, ASSISTANT]
                .into_iter()
                .find(|key| device.decoder.down.contains(key))?;
            device.decoder.suppressed.remove(&key);
            device.decoder.trigger = Some(key);
            Some(path.clone())
        });
        match held {
            Some(path) => {
                self.capture = Some((path, Instant::now(), None));
                edges.push(Edge::Press);
            }
            None => edges.push(Edge::Tap),
        }
    }
    pub fn ready(&self) -> bool {
        self.eligible && self.healthy && self.registration_ok && !self.devices.is_empty()
    }
    fn release(&mut self, edges: &mut Vec<Edge>) {
        if self.capture.take().is_some() {
            edges.push(Edge::Release);
        }
    }
    fn cancel(&mut self, reason: &str, edges: &mut Vec<Edge>) {
        self.pending = None;
        if let Some((_, start, _)) = self.capture.take() {
            eprintln!(
                "global voice: listener cancel after {:.1}s: {reason}",
                start.elapsed().as_secs_f32()
            );
            edges.push(Edge::Cancel);
        }
    }
    fn scan(&mut self) -> io::Result<()> {
        let mut paths = BTreeSet::new();
        for path in &self.allowlist {
            if !path.try_exists()? {
                continue;
            }
            let path = fs::canonicalize(path)?;
            if !event_node(&path) || !fs::metadata(&path)?.file_type().is_char_device() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "allowlisted keyboard resolves outside evdev",
                ));
            }
            // Only explicitly opted-in event nodes are inspected. Capability
            // discovery still occurs before opening the allowed evdev device.
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing event name"))?;
            let caps = fs::read_to_string(
                Path::new("/sys/class/input")
                    .join(name)
                    .join("device/capabilities/key"),
            )?;
            if advertised(&caps, F23)?
                || advertised(&caps, ASSISTANT)?
                || (self.fn_trigger && advertised(&caps, self.fn_key)?)
            {
                paths.insert(path);
            }
        }
        self.devices.retain(|path, _| paths.contains(path));
        for path in paths {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.devices.entry(path)
                && let Some(device) =
                    Device::open(entry.key(), self.fn_trigger.then_some(self.fn_key))?
            {
                entry.insert(device);
            }
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Vec<Edge> {
        let mut edges = Vec::new();
        if Instant::now() >= self.next_scan {
            self.next_scan = Instant::now() + RETRY;
            self.healthy = self.scan().is_ok();
            if !self.healthy {
                self.devices.clear();
            }
        }
        self.registration_ok = self
            .registration
            .update(
                None,
                self.eligible && self.healthy && !self.devices.is_empty(),
            )
            .is_ok();
        if self.capture.is_some() {
            let reason = if !self.eligible {
                Some("no eligible chat (voice target lost or sign-in modal)")
            } else if !self.healthy {
                Some("keyboard rescan failed")
            } else if self.devices.is_empty() {
                Some("no keyboard devices")
            } else if !self.registration_ok {
                Some("routing registration failed")
            } else if let Some((p, start, _)) = self.capture.as_ref() {
                if !self.devices.contains_key(p) {
                    Some("capturing keyboard disappeared")
                } else if start.elapsed() >= DEADLINE {
                    Some("hold exceeded the 120s deadline")
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(reason) = reason {
                self.cancel(reason, &mut edges);
            }
        } else if !self.ready() {
            self.cancel("not ready", &mut edges);
        }
        let paths: Vec<_> = self.devices.keys().cloned().collect();
        for path in paths {
            // Bound UI work even under an endlessly repeating device.
            for _ in 0..256 {
                let Some(device) = self.devices.get_mut(&path) else {
                    self.cancel("hotkey device disappeared", &mut edges);
                    break;
                };
                let event = match device.read() {
                    // SYN_DROPPED: the poll stalled (build load, reload) and
                    // key-repeat overflowed the buffer. Resync, never cancel.
                    Ok(Some(event)) if event.kind == 0 && event.code == 3 => {
                        let capturing = self.capture.as_ref().is_some_and(|(p, _, _)| p == &path);
                        match device.resync(self.fn_key) {
                            Ok((held, fn_held)) => {
                                if self
                                    .fn_hold
                                    .as_ref()
                                    .is_some_and(|hold| hold.path() == path)
                                {
                                    if !fn_held {
                                        if let Some(FnHold::Held(..)) = self.fn_hold.take() {
                                            edges.push(Edge::FnRelease);
                                        }
                                    } else if matches!(self.fn_hold, Some(FnHold::Armed(..))) {
                                        // A chord key may be among the dropped events.
                                        self.fn_hold = Some(FnHold::Spoiled(path.clone()));
                                    }
                                }
                                eprintln!(
                                    "global voice: keyboard events dropped (UI stalled); resynced, {}",
                                    match (capturing, held) {
                                        (true, true) => "hold continues",
                                        (true, false) => "key was released",
                                        _ => "no hold active",
                                    }
                                );
                                if capturing && !held {
                                    self.release(&mut edges);
                                }
                                continue;
                            }
                            Err(error) => {
                                self.devices.remove(&path);
                                self.healthy = false;
                                self.fn_cancel("keyboard resync failed", &mut edges);
                                self.cancel(
                                    &format!(
                                        "keyboard resync after dropped events failed: {error}"
                                    ),
                                    &mut edges,
                                );
                                break;
                            }
                        }
                    }
                    Ok(Some(event)) => event,
                    Ok(None) => break,
                    Err(error) => {
                        self.devices.remove(&path);
                        self.healthy = false;
                        self.fn_cancel("keyboard read failed", &mut edges);
                        self.cancel(&format!("keyboard read failed: {error}"), &mut edges);
                        break;
                    }
                };
                if self.fn_event(&path, event.kind, event.code, event.value, &mut edges) {
                    continue;
                }
                let Some(device) = self.devices.get_mut(&path) else {
                    break;
                };
                match device.decoder.event(event.kind, event.code, event.value) {
                    Some(edge @ (Edge::Press | Edge::Spawn))
                        if self.capture.is_none() && self.ready() =>
                    {
                        match self
                            .registration
                            .capture(event.sec as u64 * 1_000_000_000 + event.usec as u64 * 1_000)
                        {
                            Ok(Some(lock)) => {
                                self.capture = Some((path.clone(), Instant::now(), Some(lock)));
                                edges.push(edge);
                            }
                            Ok(None) => {}
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                                self.pending = Some((
                                    path.clone(),
                                    event.sec as u64 * 1_000_000_000 + event.usec as u64 * 1_000,
                                    edge,
                                ));
                            }
                            Err(_) => {
                                self.registration_ok = false;
                            }
                        }
                    }
                    Some(Edge::Release)
                        if self.capture.as_ref().is_some_and(|(p, _, _)| p == &path) =>
                    {
                        self.release(&mut edges)
                    }
                    _ => {}
                }
            }
        }
        // A short routing-lock collision must not lose a physical press. Drain
        // key-up first so a released key can never become a delayed capture.
        if let Some((path, stamp, edge)) = self.pending.take()
            && self.capture.is_none()
            && self.ready()
            && self
                .devices
                .get(&path)
                .is_some_and(|d| d.decoder.trigger.is_some())
        {
            match self.registration.capture(stamp) {
                Ok(Some(lock)) => {
                    self.capture = Some((path, Instant::now(), Some(lock)));
                    edges.push(edge);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.pending = Some((path, stamp, edge))
                }
                Err(_) => self.registration_ok = false,
                Ok(None) => {}
            }
        }
        // After draining, so a key-up during startup is already applied.
        self.adopt(&mut edges);
        self.fn_tick(&mut edges);
        edges
    }
}
