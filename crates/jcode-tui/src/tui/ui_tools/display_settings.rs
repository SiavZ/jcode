// Purpose: Read whether tool rows show technical detail and shell output.
// Invariants: Tests set both values per thread and never read the user's configuration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/display_settings.rs
// └── crates/jcode-base/src/config.rs
/// Whether the dimmed technical detail (command, path, args) should render
/// alongside a model-provided intent on tool rows. Rows without an intent
/// always fall back to the technical detail regardless of this setting.
#[cfg(not(test))]
pub(crate) fn show_tool_call_details() -> bool {
    crate::config::config().display.tool_call_details
}

#[cfg(test)]
pub(crate) fn show_tool_call_details() -> bool {
    tests_tool_call_details_override::get()
}

#[cfg(test)]
pub(crate) mod tests_tool_call_details_override {
    use std::cell::Cell;

    thread_local! {
        static SHOW_DETAILS: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn get() -> bool {
        SHOW_DETAILS.with(Cell::get)
    }

    pub(crate) fn set(value: bool) {
        SHOW_DETAILS.with(|cell| cell.set(value));
    }
}

#[cfg(not(test))]
pub(crate) fn show_bash_output() -> bool {
    crate::config::config().display.show_bash_output
}

#[cfg(test)]
pub(crate) fn show_bash_output() -> bool {
    tests_show_bash_output_override::get()
}

#[cfg(test)]
pub(crate) mod tests_show_bash_output_override {
    use std::cell::Cell;

    thread_local! {
        static SHOW_OUTPUT: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn get() -> bool {
        SHOW_OUTPUT.with(Cell::get)
    }

    pub(crate) fn set(value: bool) {
        SHOW_OUTPUT.with(|cell| cell.set(value));
    }
}
