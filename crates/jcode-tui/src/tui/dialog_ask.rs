// Purpose: Sequence ask-user requests and present numbered answer choices with a free-text option.
// Invariants: Queue parallel requests in order, reset per-question choices and remove interrupted requests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-base/src/protocol.rs
// └── crates/jcode-tui/src/tui/dialog.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_ask_tests.rs
// └── crates/jcode-tui/src/tui/dialog_rendering.rs
//! `ask_user` question dialog: one question at a time, numbered options, an
//! "Other" row that takes free text, and checkboxes for multi-select.
use super::*;

impl AskState {
    pub(super) fn question(&self) -> &AskUserQuestion {
        &self.request.questions[self.answers.len()]
    }

    fn start(&mut self, request: AskRequest) {
        self.checked = vec![false; request.questions[0].options.len()];
        self.request = request;
        self.answers.clear();
        self.other.clear();
    }
}

impl Dialog {
    pub fn ask_user(request_id: String, questions: Vec<AskUserQuestion>) -> Self {
        let mut dialog = Self {
            stack: Vec::new(),
            mcp: None,
            skills: None,
            plugin: None,
            rewind: None,
            ask: None,
            pending_rewind: false,
            status: None,
            tasks: None,
            pending_mcp: None,
        };
        dialog.queue_ask_user(request_id, questions);
        dialog
    }

    pub fn is_ask_user(&self) -> bool {
        self.ask.is_some()
    }

    /// Show these questions now, or after the open ones when already asking.
    pub fn queue_ask_user(&mut self, request_id: String, questions: Vec<AskUserQuestion>) {
        // The daemon validates these; never index into an empty list.
        if questions.is_empty() || questions.iter().any(|q| q.options.is_empty()) {
            return;
        }
        let request = AskRequest {
            request_id,
            questions,
        };
        match self.ask.as_mut() {
            Some(ask) => ask.queued.push_back(request),
            None => {
                self.ask = Some(AskState {
                    checked: vec![false; request.questions[0].options.len()],
                    request,
                    answers: Vec::new(),
                    other: String::new(),
                    queued: VecDeque::new(),
                });
                self.stack = vec![self.ask_view()];
            }
        }
    }

    /// The daemon closed this request (interrupted call): drop its questions.
    /// Returns whether nothing is left to ask.
    pub fn ask_user_closed(&mut self, request_id: &str) -> bool {
        let Some(ask) = self.ask.as_mut() else {
            return true;
        };
        ask.queued.retain(|r| r.request_id != request_id);
        if ask.request.request_id == request_id {
            return self.next_ask_user();
        }
        false
    }

    /// Advance to the next queued request. Returns whether none is left.
    pub(super) fn next_ask_user(&mut self) -> bool {
        let Some(ask) = self.ask.as_mut() else {
            return true;
        };
        match ask.queued.pop_front() {
            Some(request) => {
                ask.start(request);
                self.stack = vec![self.ask_view()];
                false
            }
            None => {
                self.ask = None;
                self.stack.clear();
                true
            }
        }
    }

    pub(super) fn ask_view(&self) -> View {
        let mut view = View::new(Route::AskUser, "");
        let Some(ask) = self.ask.as_ref() else {
            return view;
        };
        let question = ask.question();
        view.title = format!(
            "Question {}/{} · {}",
            ask.answers.len() + 1,
            ask.request.questions.len(),
            question.header
        );
        view.body.push(question.question.clone());
        view.numbered = true;
        let checkbox = |on: bool| if on { "[x] " } else { "[ ] " };
        for (index, option) in question.options.iter().enumerate() {
            let mut label = option.label.clone();
            if question.multi_select {
                label.insert_str(0, checkbox(ask.checked[index]));
            }
            view.items.push(Item {
                group: None,
                icon: None,
                label,
                meta: vec![option.description.clone()],
                search_text: String::new(),
                action: None,
            });
        }
        let mut other = if ask.other.is_empty() {
            "Other (type your answer)".to_string()
        } else {
            format!("Other: {}", ask.other)
        };
        if question.multi_select {
            other.insert_str(0, checkbox(!ask.other.is_empty()));
        }
        // The Other row shows the end of long text, where the user types.
        view.tail_item = Some(question.options.len());
        let mut rows = vec![other];
        if question.multi_select {
            let last = ask.answers.len() + 1 == ask.request.questions.len();
            rows.push(if last { "Submit" } else { "Next" }.to_string());
        }
        for label in rows {
            view.items.push(Item {
                group: None,
                icon: None,
                label,
                meta: Vec::new(),
                search_text: String::new(),
                action: None,
            });
        }
        view
    }

    pub(super) fn ask_hint(&self, view: &View) -> String {
        let Some(ask) = self.ask.as_ref() else {
            return String::new();
        };
        let question = ask.question();
        if view.selected == question.options.len() {
            "Type your answer · Enter to submit · Esc to dismiss".into()
        } else if question.multi_select {
            "↑/↓ to navigate · Space to toggle · Enter on Submit · Esc to dismiss".into()
        } else {
            "↑/↓ to navigate · Enter to select · Esc to dismiss".into()
        }
    }
}
