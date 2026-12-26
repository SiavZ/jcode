use super::{App, KeyCode, KeyModifiers, insert_input_text_with_undo, text_input_for_key};
use std::borrow::Cow;

#[derive(Default)]
pub(in crate::tui::app) struct OscColorReplyFilter {
    pending: String,
}

impl OscColorReplyFilter {
    pub(in crate::tui::app) fn reset(&mut self) {
        self.pending.clear();
    }

    pub(super) fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn filter<'a>(&mut self, text: &'a str) -> Cow<'a, str> {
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
            let Some(body) = self
                .pending
                .strip_prefix("\x1b]")
                .or_else(|| self.pending.strip_prefix('\u{9d}'))
            else {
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
    pub(in crate::tui::app) fn consume_terminal_reply_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        text_input: Option<&str>,
    ) -> bool {
        if (code, modifiers) == (KeyCode::Char(']'), KeyModifiers::ALT) {
            self.terminal_reply_filter.reset();
            self.terminal_reply_filter.pending.push_str("\x1b]");
            return true;
        }
        if !self.terminal_reply_filter.is_pending() {
            return false;
        }
        let text = match (code, modifiers) {
            (KeyCode::Char('\\'), KeyModifiers::ALT) => Some("\x1b\\".into()),
            (KeyCode::Char('g'), KeyModifiers::CONTROL)
            | (KeyCode::Char('\x07'), KeyModifiers::NONE) => Some("\x07".into()),
            (KeyCode::Char(_), m)
                if !m.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                text_input
                    .map(str::to_owned)
                    .or_else(|| text_input_for_key(code, modifiers))
            }
            _ => None,
        };
        if let Some(text) = text {
            insert_input_text_with_undo(self, &text, true);
            true
        } else {
            self.terminal_reply_filter.reset();
            false
        }
    }
}
