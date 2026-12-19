// Purpose: Represent saved lid settings and apply or restore them through pmset or Windows power plans.
// Invariants: Reject incompatible snapshots, use noninteractive macOS commands and preserve the original Windows scheme identity.
// Outbound module/file tree:
// crates/jcode-companion/src/lid_override/backend.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/windows/power.rs
// ├── external: pmset [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/lid_override/backend.rs
// ├── crates/jcode-companion/src/lid_override.rs
// └── crates/jcode-companion/src/lid_override/tests.rs
use serde::{Deserialize, Serialize};
use std::io;

/// Original lid-related settings captured before jcode changed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "snake_case")]
pub enum LidSnapshot {
    Macos {
        sleep_disabled: bool,
    },
    Windows {
        /// Active power scheme GUID, in canonical string form.
        scheme: String,
        ac_lid_action: u32,
        dc_lid_action: u32,
    },
    /// Test-only backend state.
    Fake {
        value: u32,
    },
}

/// Platform operations needed to override and restore the lid action.
pub trait LidBackend {
    /// Capture the current settings so they can be restored later.
    fn snapshot(&self) -> io::Result<LidSnapshot>;
    /// Make a lid close keep the machine running.
    fn block(&self, original: &LidSnapshot) -> io::Result<()>;
    /// Put back the settings from `original`.
    fn restore(&self, original: &LidSnapshot) -> io::Result<()>;
}

#[cfg(target_os = "macos")]
pub(super) fn platform_backend() -> Option<Box<dyn LidBackend + Send>> {
    Some(Box::new(macos::MacosPmset))
}

#[cfg(windows)]
pub(super) fn platform_backend() -> Option<Box<dyn LidBackend + Send>> {
    Some(Box::new(windows::WindowsLidAction))
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn platform_backend() -> Option<Box<dyn LidBackend + Send>> {
    None
}

/// Parse the `SleepDisabled` flag out of `pmset -g` output.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub(super) fn parse_pmset_sleep_disabled(output: &str) -> bool {
    output.lines().any(|line| {
        let mut parts = line.split_whitespace();
        parts.next() == Some("SleepDisabled") && parts.next() == Some("1")
    })
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{LidBackend, LidSnapshot};
    use std::io;
    use std::process::Stdio;

    pub(super) struct MacosPmset;

    fn set_disablesleep(on: bool) -> io::Result<()> {
        let output = jcode_env::command("sudo")
            .args(["-n", "/usr/bin/pmset", "-a", "disablesleep"])
            .arg(if on { "1" } else { "0" })
            .stdin(Stdio::null())
            .output()?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "`sudo -n pmset -a disablesleep` failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            ))
        }
    }

    impl LidBackend for MacosPmset {
        fn snapshot(&self) -> io::Result<LidSnapshot> {
            let output = jcode_env::command("/usr/bin/pmset")
                .arg("-g")
                .stdin(Stdio::null())
                .output()?;
            if !output.status.success() {
                return Err(io::Error::other("`pmset -g` failed"));
            }
            Ok(LidSnapshot::Macos {
                sleep_disabled: super::parse_pmset_sleep_disabled(&String::from_utf8_lossy(
                    &output.stdout,
                )),
            })
        }

        fn block(&self, original: &LidSnapshot) -> io::Result<()> {
            match original {
                // Sleep is already disabled by the user: nothing to change.
                LidSnapshot::Macos {
                    sleep_disabled: true,
                } => Ok(()),
                _ => set_disablesleep(true),
            }
        }

        fn restore(&self, original: &LidSnapshot) -> io::Result<()> {
            match original {
                LidSnapshot::Macos { sleep_disabled } => set_disablesleep(*sleep_disabled),
                other => Err(io::Error::other(format!(
                    "journal snapshot {other:?} does not belong to macOS"
                ))),
            }
        }
    }
}

/// Format a GUID in canonical `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` form.
#[cfg_attr(not(any(test, windows)), allow(dead_code))]
pub(super) fn format_guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> String {
    format!(
        "{data1:08x}-{data2:04x}-{data3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        data4[0], data4[1], data4[2], data4[3], data4[4], data4[5], data4[6], data4[7]
    )
}

/// Parse a canonical GUID string back into its parts.
#[cfg_attr(not(any(test, windows)), allow(dead_code))]
pub(super) fn parse_guid(text: &str) -> Option<(u32, u16, u16, [u8; 8])> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // Exactly 32 validated hex digits fit in u128. Decode without a fallible reparse.
    let value = hex.bytes().fold(0u128, |value, digit| {
        let digit = match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            _ => digit - b'A' + 10,
        };
        (value << 4) | u128::from(digit)
    });
    Some((
        (value >> 96) as u32,
        (value >> 80) as u16,
        (value >> 64) as u16,
        (value as u64).to_be_bytes(),
    ))
}

#[cfg(windows)]
mod windows {
    use super::{LidBackend, LidSnapshot};
    use jcode_sys::windows::power::{GUID, active_scheme, read_lid_action, write_lid_action};
    use std::io;

    /// `LIDACTION` value meaning "Do nothing".
    const LID_ACTION_DO_NOTHING: u32 = 0;

    pub(super) struct WindowsLidAction;

    fn scheme_from_snapshot(scheme: &str) -> io::Result<GUID> {
        let (data1, data2, data3, data4) = super::parse_guid(scheme)
            .ok_or_else(|| io::Error::other(format!("invalid scheme GUID {scheme:?}")))?;
        Ok(GUID {
            data1,
            data2,
            data3,
            data4,
        })
    }

    impl LidBackend for WindowsLidAction {
        fn snapshot(&self) -> io::Result<LidSnapshot> {
            let scheme = active_scheme()?;
            let (ac, dc) = read_lid_action(&scheme)?;
            Ok(LidSnapshot::Windows {
                scheme: super::format_guid(scheme.data1, scheme.data2, scheme.data3, scheme.data4),
                ac_lid_action: ac,
                dc_lid_action: dc,
            })
        }

        fn block(&self, original: &LidSnapshot) -> io::Result<()> {
            match original {
                LidSnapshot::Windows { scheme, .. } => write_lid_action(
                    &scheme_from_snapshot(scheme)?,
                    LID_ACTION_DO_NOTHING,
                    LID_ACTION_DO_NOTHING,
                ),
                other => Err(io::Error::other(format!(
                    "journal snapshot {other:?} does not belong to Windows"
                ))),
            }
        }

        fn restore(&self, original: &LidSnapshot) -> io::Result<()> {
            match original {
                LidSnapshot::Windows {
                    scheme,
                    ac_lid_action,
                    dc_lid_action,
                } => write_lid_action(
                    &scheme_from_snapshot(scheme)?,
                    *ac_lid_action,
                    *dc_lid_action,
                ),
                other => Err(io::Error::other(format!(
                    "journal snapshot {other:?} does not belong to Windows"
                ))),
            }
        }
    }
}
