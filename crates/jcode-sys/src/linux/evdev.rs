// Purpose: Read Linux input events and configure device masks, key queries and clocks.
// Invariants: Encode ioctl buffer sizes and distinguish nonblocking reads from truncated native event records.
// Outbound module/file tree:
// crates/jcode-sys/src/linux/evdev.rs
// ├── crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-sys/src/unix_io.rs
// ├── external: libc [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sys/src/linux/evdev.rs
// ├── crates/jcode-sys/src/linux.rs
// ├── crates/jcode-voice/src/global/hotkey/device.rs
// ├── crates/jcode-voice/src/global/hotkey/tests.rs
// └── crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
use std::io;
use std::os::fd::{AsFd, AsRawFd};

/// One `struct input_event`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Event {
    pub sec: i64,
    pub usec: i64,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// Size in bytes of the native `struct input_event`.
pub const EVENT_SIZE: usize = std::mem::size_of::<RawEvent>();

impl Event {
    /// Native-ABI bytes of this event, as the kernel would deliver it.
    /// Useful for feeding a pipe that stands in for a device in tests.
    pub fn to_bytes(&self) -> Vec<u8> {
        let raw = RawEvent {
            time: libc::timeval {
                tv_sec: self.sec as _,
                tv_usec: self.usec as _,
            },
            kind: self.kind,
            code: self.code,
            value: self.value,
        };
        // SAFETY: `raw` is a fully initialised plain-old-data struct with
        // no padding (timeval is two longs, followed by 2+2+4 bytes), read
        // for exactly its own size while it is alive.
        unsafe { std::slice::from_raw_parts((&raw as *const RawEvent).cast::<u8>(), EVENT_SIZE) }
            .to_vec()
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
struct RawMask {
    kind: u32,
    size: u32,
    pointer: u64,
}

fn request(write: bool, nr: u8, size: usize) -> libc::c_ulong {
    (((if write { 1u32 } else { 2 }) << 30)
        | ((size as u32) << 16)
        | (u32::from(b'E') << 8)
        | u32::from(nr)) as libc::c_ulong
}

fn ioctl(fd: &impl AsFd, req: libc::c_ulong, arg: *mut libc::c_void) -> io::Result<()> {
    // SAFETY: private helper. Every caller encodes the exact byte size of
    // the object `arg` points to into `req`, so the kernel never reads or
    // writes past it.
    if unsafe { libc::syscall(libc::SYS_ioctl, fd.as_fd().as_raw_fd(), req, arg) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// `EVIOCGBIT(kind)`: which codes of event type `kind` the device supports.
pub fn get_bits(fd: &impl AsFd, kind: u8, bits: &mut [u8]) -> io::Result<()> {
    ioctl(
        fd,
        request(false, 0x20 + kind, bits.len()),
        bits.as_mut_ptr().cast(),
    )
}

/// `EVIOCGKEY`: bitmap of keys currently held.
pub fn get_key_state(fd: &impl AsFd, bits: &mut [u8]) -> io::Result<()> {
    ioctl(
        fd,
        request(false, 0x18, bits.len()),
        bits.as_mut_ptr().cast(),
    )
}

/// `EVIOCSMASK`: deliver only the codes set in `bits` for event `kind`.
pub fn set_mask(fd: &impl AsFd, kind: u32, bits: &[u8]) -> io::Result<()> {
    let mut mask = RawMask {
        kind,
        size: bits.len() as u32,
        pointer: bits.as_ptr() as u64,
    };
    ioctl(
        fd,
        request(true, 0x93, std::mem::size_of::<RawMask>()),
        (&mut mask as *mut RawMask).cast(),
    )
}

/// `EVIOCSCLOCKID`: timestamp clock for subsequent events.
pub fn set_clock(fd: &impl AsFd, clock: libc::clockid_t) -> io::Result<()> {
    let mut clock: libc::c_int = clock;
    ioctl(
        fd,
        request(true, 0xa0, std::mem::size_of::<libc::c_int>()),
        (&mut clock as *mut libc::c_int).cast(),
    )
}

/// Read one event. `Ok(None)` when a non-blocking device has none queued.
pub fn read_event(fd: &impl AsFd) -> io::Result<Option<Event>> {
    let mut raw = RawEvent {
        time: libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        },
        kind: 0,
        code: 0,
        value: 0,
    };
    let size = std::mem::size_of::<RawEvent>();
    // SAFETY: `raw` is a writable, aligned input_event of exactly `size` bytes.
    let n = unsafe {
        libc::read(
            fd.as_fd().as_raw_fd(),
            (&mut raw as *mut RawEvent).cast(),
            size,
        )
    };
    if n == size as isize {
        #[allow(clippy::unnecessary_cast)]
        return Ok(Some(Event {
            sec: raw.time.tv_sec as i64,
            usec: raw.time.tv_usec as i64,
            kind: raw.kind,
            code: raw.code,
            value: raw.value,
        }));
    }
    if n < 0 {
        let err = io::Error::last_os_error();
        return if err.kind() == io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(err)
        };
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "short evdev read",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "Miri does not emulate ioctl")]
    fn non_input_devices_are_rejected() {
        let file = std::fs::File::open("/dev/null").unwrap();
        let mut bits = [0u8; 96];
        assert!(get_bits(&file, 1, &mut bits).is_err());
        assert!(get_key_state(&file, &mut bits).is_err());
        assert!(set_mask(&file, 1, &bits).is_err());
        assert!(set_clock(&file, libc::CLOCK_MONOTONIC).is_err());
        // /dev/null reads EOF, which is a short read.
        assert!(read_event(&file).is_err());
        assert_eq!(request(false, 0x18, 96), 0x8060_4518);
        assert_eq!(request(true, 0x93, 16), 0x4010_4593);
        assert_eq!(std::mem::size_of::<RawMask>(), 16);
    }

    #[test]
    fn events_round_trip_through_a_pipe() {
        let (read, write) = crate::pipe().unwrap();
        let event = Event {
            sec: 7,
            usec: 9,
            kind: 1,
            code: 30,
            value: 1,
        };
        let bytes = event.to_bytes();
        assert_eq!(bytes.len(), EVENT_SIZE);
        // Keep the writer open so the drained pipe reports EAGAIN, not EOF.
        let mut writer = std::fs::File::from(write);
        std::io::Write::write_all(&mut writer, &bytes).unwrap();
        assert_eq!(read_event(&read).unwrap(), Some(event));
        crate::set_nonblocking(&read).unwrap();
        assert_eq!(read_event(&read).unwrap(), None);
    }
}
