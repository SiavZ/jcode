// Purpose: Pass the active terminal modes to the next process image.
// Invariants: The handoff value is used only when it names every mode.
// Outbound module/file tree:
// src/cli/terminal/exec_handoff.rs
// └── none
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InheritedTerminalModes {
    pub(super) mouse_capture: bool,
    pub(super) keyboard_enhanced: bool,
    pub(super) focus_change: bool,
}

impl InheritedTerminalModes {
    pub(super) fn encode(self) -> String {
        format!(
            "mouse={},keyboard={},focus={}",
            u8::from(self.mouse_capture),
            u8::from(self.keyboard_enhanced),
            u8::from(self.focus_change)
        )
    }

    pub(super) fn decode(value: &str) -> Option<Self> {
        let mut modes = Self {
            mouse_capture: false,
            keyboard_enhanced: false,
            focus_change: false,
        };
        let mut seen = 0u8;
        for field in value.split(',') {
            let (name, raw) = field.split_once('=')?;
            let enabled = match raw {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            match name {
                "mouse" => {
                    modes.mouse_capture = enabled;
                    seen |= 1;
                }
                "keyboard" => {
                    modes.keyboard_enhanced = enabled;
                    seen |= 2;
                }
                "focus" => {
                    modes.focus_change = enabled;
                    seen |= 4;
                }
                _ => return None,
            }
        }
        (seen == 7).then_some(modes)
    }
}

pub(super) fn has_terminal_exec_handoff(
    is_resuming: bool,
    inherited_modes: Option<InheritedTerminalModes>,
) -> bool {
    is_resuming && inherited_modes.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_terminal_modes_roundtrip() {
        let modes = InheritedTerminalModes {
            mouse_capture: true,
            keyboard_enhanced: false,
            focus_change: true,
        };
        assert_eq!(InheritedTerminalModes::decode(&modes.encode()), Some(modes));
    }

    #[test]
    fn inherited_terminal_modes_reject_malformed_values() {
        assert_eq!(InheritedTerminalModes::decode("mouse=1,keyboard=1"), None);
        assert_eq!(
            InheritedTerminalModes::decode("mouse=yes,keyboard=1,focus=1"),
            None
        );
    }

    #[test]
    fn resume_requires_valid_terminal_handoff_metadata() {
        let modes = InheritedTerminalModes {
            mouse_capture: true,
            keyboard_enhanced: true,
            focus_change: true,
        };
        assert!(has_terminal_exec_handoff(true, Some(modes)));
        assert!(!has_terminal_exec_handoff(true, None));
        assert!(!has_terminal_exec_handoff(false, Some(modes)));
    }
}
