// Purpose: Apply typed answers, pasted text and option keys to the current question.
// Invariants: Accept paste only in the free-text row and return the request ID with submitted or dismissed answers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_ask.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// └── crates/jcode-tui/src/tui/dialog_ask_tests.rs
use super::*;

impl Dialog {
    /// Bracketed paste goes into a focused Other field and nowhere else.
    pub fn paste_ask_user(&mut self, text: &str) {
        let (Some(ask), Some(view)) = (self.ask.as_mut(), self.stack.last()) else {
            return;
        };
        if view.selected == ask.question().options.len() {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            ask.other.push_str(&text);
            self.rebuild();
        }
    }

    pub(super) fn handle_ask_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> DialogKey {
        let (Some(ask), Some(view)) = (self.ask.as_mut(), self.stack.last_mut()) else {
            return DialogKey::Close;
        };
        let options = ask.question().options.len();
        let multi = ask.question().multi_select;
        let count = view.items.len();
        let on_other = view.selected == options;
        let typing = !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let mut activate = None;
        match code {
            KeyCode::Esc => return self.answer_ask_user(None),
            KeyCode::Char('c' | 'd') if modifiers.contains(KeyModifiers::CONTROL) => {
                return self.answer_ask_user(None);
            }
            KeyCode::Up | KeyCode::BackTab => view.selected = (view.selected + count - 1) % count,
            KeyCode::Down | KeyCode::Tab => view.selected = (view.selected + 1) % count,
            KeyCode::Enter => activate = Some(view.selected),
            KeyCode::Backspace if on_other => {
                ask.other.pop();
            }
            KeyCode::Char(ch) if on_other && typing => ask.other.push(ch),
            KeyCode::Char(' ') if multi => activate = Some(view.selected),
            KeyCode::Char(digit @ '1'..='9') if typing => {
                let index = digit as usize - '1' as usize;
                if index < count {
                    view.selected = index;
                    // Digits pick plain options; Other and Submit just get focus.
                    activate = (index < options).then_some(index);
                }
            }
            _ => {}
        }
        if let Some(row) = activate {
            let Some(ask) = self.ask.as_mut() else {
                return DialogKey::Close;
            };
            if row < options && multi {
                ask.checked[row] = !ask.checked[row];
            } else {
                let question = ask.question();
                let mut answers: Vec<String> = if row < options {
                    vec![question.options[row].label.clone()]
                } else {
                    question
                        .options
                        .iter()
                        .zip(&ask.checked)
                        .filter(|(_, on)| **on)
                        .map(|(option, _)| option.label.clone())
                        .collect()
                };
                let other = ask.other.trim();
                if row >= options && !other.is_empty() {
                    answers.push(other.to_string());
                }
                // A single-select Other row needs text before it counts.
                if !multi && answers.is_empty() {
                    return DialogKey::Handled;
                }
                let question = question.question.clone();
                ask.answers.push(AskUserAnswer { question, answers });
                if ask.answers.len() == ask.request.questions.len() {
                    let answers = std::mem::take(&mut ask.answers);
                    return self.answer_ask_user(Some(answers));
                }
                ask.checked = vec![false; ask.question().options.len()];
                ask.other.clear();
                self.stack = vec![self.ask_view()];
                return DialogKey::Handled;
            }
        }
        self.rebuild();
        DialogKey::Handled
    }

    fn answer_ask_user(&mut self, answers: Option<Vec<AskUserAnswer>>) -> DialogKey {
        let Some(ask) = self.ask.as_ref() else {
            return DialogKey::Close;
        };
        let request_id = ask.request.request_id.clone();
        self.next_ask_user();
        DialogKey::AskUser {
            request_id,
            answers,
        }
    }
}
