// Purpose: Turn VT mouse reporting on or off for Windows consoles.
// Invariants: Other platforms do nothing.
// Outbound module/file tree:
// src/cli/terminal/windows_mouse.rs
// └── external: std [runtime]
use std::io;
#[cfg(windows)]
use std::io::Write;

// Crossterm's Windows implementation enables Win32 console mouse input but does
// not emit the VT mouse-tracking modes. Windows Terminal and other ConPTY hosts
// use those VT modes to decide whether a wheel detent is a mouse event or should
// be translated into Up/Down keys in the alternate screen. Without this second
// signal, wheel scrolling can accidentally browse prompt history instead of the
// chat transcript even though crossterm reports mouse capture as enabled.
#[cfg(any(windows, test))]
//
// Only request SGR (1006) encoding. Hosts that honor urxvt mode 1015 emit
// `ESC[67;x;yM` reports that ConPTY's input parser cannot translate back into
// Win32 mouse events, so they leaked into the prompt as literal text.
const WINDOWS_VT_MOUSE_ENABLE: &[u8] = b"\x1b[?1015l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h";
#[cfg(any(windows, test))]
const WINDOWS_VT_MOUSE_DISABLE: &[u8] = b"\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l";

#[cfg(windows)]
pub(super) fn sync_windows_vt_mouse_capture(enabled: bool) -> io::Result<()> {
    let sequence = if enabled {
        WINDOWS_VT_MOUSE_ENABLE
    } else {
        WINDOWS_VT_MOUSE_DISABLE
    };
    let stdout = io::stdout();
    let mut stdout = stdout.lock();
    stdout.write_all(sequence)?;
    stdout.flush()
}

#[cfg(not(windows))]
pub(super) fn sync_windows_vt_mouse_capture(_enabled: bool) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_vt_mouse_modes_enable_and_disable_the_same_tracking_protocols() {
        let enable = String::from_utf8_lossy(WINDOWS_VT_MOUSE_ENABLE);
        let disable = String::from_utf8_lossy(WINDOWS_VT_MOUSE_DISABLE);
        assert!(
            !enable.contains("?1015h"),
            "urxvt mouse encoding leaks raw reports through ConPTY"
        );
        assert!(disable.contains("?1015l"), "still clear stale urxvt mode");
        for mode in ["1000", "1002", "1003", "1006"] {
            assert!(
                enable.contains(&format!("?{mode}h")),
                "enable sequence must turn on VT mouse mode {mode}"
            );
            assert!(
                disable.contains(&format!("?{mode}l")),
                "disable sequence must turn off VT mouse mode {mode}"
            );
        }
    }
}
