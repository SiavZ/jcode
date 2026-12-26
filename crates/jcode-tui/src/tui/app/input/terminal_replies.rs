use super::{
    App, KeyCode, KeyModifiers, handle_text_input, insert_filtered_input_text, text_input_for_key,
};
use crate::tui::terminal_events::{PREFIX_TIMEOUT, REPORT_TIMEOUT};
use std::borrow::Cow;
use std::time::Instant;

#[derive(Default)]
pub(in crate::tui::app) struct OscColorReplyFilter {
    pending: String,
    /// When `pending` last changed.
    pub(in crate::tui::app) held_at: Option<Instant>,
}

impl OscColorReplyFilter {
    pub(in crate::tui::app) fn reset(&mut self) {
        self.pending.clear();
        self.held_at = None;
    }

    pub(super) fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn body(&self) -> Option<&str> {
        self.pending
            .strip_prefix("\x1b]")
            .or_else(|| self.pending.strip_prefix('\u{9d}'))
    }

    fn holds_text(&self) -> bool {
        self.body().is_some_and(|body| !body.is_empty())
    }

    fn start(&mut self) {
        self.pending.push_str("\x1b]");
        self.held_at = Some(Instant::now());
    }

    fn drop_complete_reply(&mut self) -> bool {
        let complete = self
            .body()
            .is_some_and(|body| valid_color_prefix(body, true));
        if complete {
            self.reset();
        }
        complete
    }

    fn extended_by(&self, text: &str) -> bool {
        self.body()
            .is_some_and(|body| valid_color_prefix(&format!("{body}{text}"), false))
    }

    fn take_held(&mut self) -> String {
        let held = self.body().map_or_else(String::new, |body| {
            body.strip_suffix('\x1b').unwrap_or(body).to_owned()
        });
        self.reset();
        held
    }

    fn is_stale(&self) -> bool {
        // A lone number is probably typed text, so show it sooner.
        let limit = if self.holds_text() && !self.pending.contains(';') {
            PREFIX_TIMEOUT
        } else {
            REPORT_TIMEOUT
        };
        self.held_at.is_some_and(|at| at.elapsed() >= limit)
    }

    pub(super) fn filter<'a>(&mut self, text: &'a str) -> Cow<'a, str> {
        // An escape that ended the previous text must not swallow this one.
        if self.pending == "\x1b" && !text.starts_with(']') {
            self.reset();
        }
        if !self.is_pending() && !text.contains(['\x1b', '\u{9d}']) {
            return Cow::Borrowed(text);
        }
        let mut clean = String::with_capacity(text.len());
        for ch in text.chars() {
            if !self.is_pending() && !matches!(ch, '\x1b' | '\u{9d}') {
                clean.push(ch);
                continue;
            }
            self.pending.push(ch);
            if self.pending == "\x1b" {
                continue;
            }
            let Some(body) = self.body() else {
                clean.push_str(&self.pending);
                self.reset();
                continue;
            };
            let terminated = body
                .strip_suffix(['\x07', '\u{9c}'])
                .or_else(|| body.strip_suffix("\x1b\\"));
            let color = terminated.unwrap_or_else(|| body.strip_suffix('\x1b').unwrap_or(body));
            if !valid_color_prefix(color, terminated.is_some()) {
                clean.push_str(color);
            } else if terminated.is_none() {
                continue;
            }
            self.reset();
        }
        self.held_at = self.is_pending().then(Instant::now);
        Cow::Owned(clean)
    }
}

fn valid_color_prefix(body: &str, complete: bool) -> bool {
    // OSC 10–19 use three or four components of at most four hex digits each.
    let Some((command, value)) = body.split_once(';') else {
        return !complete
            && (body.is_empty() || body == "1" || matches!(body.as_bytes(), [b'1', b'0'..=b'9']));
    };
    if !matches!(command.as_bytes(), [b'1', b'0'..=b'9']) {
        return false;
    }
    let Some((kind, digits)) = value.split_once(':') else {
        return !complete && ("rgb:".starts_with(value) || "rgba:".starts_with(value));
    };
    let count = match kind {
        "rgb" => 3,
        "rgba" => 4,
        _ => return false,
    };
    let mut parts = digits.split('/').peekable();
    let mut seen = 0;
    while let Some(part) = parts.next() {
        seen += 1;
        if seen > count
            || part.len() > 4
            || !part.bytes().all(|b| b.is_ascii_hexdigit())
            || (part.is_empty() && (complete || parts.peek().is_some()))
        {
            return false;
        }
    }
    !complete || seen == count
}

impl App {
    /// Returns true when the key must not be dispatched.
    pub(in crate::tui::app) fn consume_terminal_reply_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        text_input: Option<&str>,
    ) -> bool {
        // Private login keys never reach the composer's filter, so filter them here.
        let private = self.remote_login.is_some();
        if (code, modifiers) == (KeyCode::Char(']'), KeyModifiers::ALT) {
            self.release_terminal_reply();
            self.terminal_reply_filter.start();
            // A reply starts with the next-prompt chord, which must keep working.
            return private;
        }
        if !self.terminal_reply_filter.is_pending() {
            return false;
        }
        let ends_reply = matches!(
            (code, modifiers),
            (KeyCode::Char('\\'), KeyModifiers::ALT)
                | (KeyCode::Char('g'), KeyModifiers::CONTROL)
                | (KeyCode::Char('\x07' | '\u{9c}'), KeyModifiers::NONE)
        );
        if ends_reply && self.terminal_reply_filter.drop_complete_reply() {
            return true;
        }
        let shortcut =
            modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        let text = text_input
            .map(str::to_owned)
            .or_else(|| text_input_for_key(code, modifiers))
            .filter(|_| matches!(code, KeyCode::Char(_)) && !shortcut);
        if let Some(text) = text.filter(|text| self.terminal_reply_filter.extended_by(text)) {
            // An open picker or overlay may own the first character, so dispatch that one.
            let held = self.terminal_reply_filter.holds_text();
            return (private || held) && handle_text_input(self, &text);
        }
        self.release_terminal_reply();
        false
    }

    pub(super) fn release_terminal_reply(&mut self) -> bool {
        let held = self.terminal_reply_filter.take_held();
        if held.is_empty() {
            return false;
        }
        if !self.append_ssh_login_input(&held) {
            insert_filtered_input_text(self, &held, true);
        }
        true
    }

    pub(in crate::tui::app) fn release_stale_terminal_reply(&mut self) -> bool {
        self.terminal_reply_filter.is_stale() && self.release_terminal_reply()
    }
}
