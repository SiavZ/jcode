// Purpose: Translate key events into stack navigation, filtering and typed dialog actions.
// Invariants: Avoid duplicate pending MCP operations and respect busy plugin state, task identity and ask-user input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog_ask_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// └── crates/jcode-tui/src/tui/dialog_tests.rs
use super::*;

impl Dialog {
    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> DialogKey {
        if self.ask.is_some() {
            return self.handle_ask_key(code, modifiers);
        }
        if self.plugin.is_some() {
            self.rebuild();
            if self.handle_plugin_key(code) {
                return DialogKey::Handled;
            }
        }
        if self.pending_rewind {
            return DialogKey::Handled;
        }
        if self.tasks.is_some()
            && modifiers.is_empty()
            && let Some(key) = self.tasks_key(code)
        {
            return key;
        }
        let Some(view) = self.stack.last_mut() else {
            return DialogKey::Close;
        };
        let visible = view.visible();
        let count = visible.len();
        let typing = !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match code {
            KeyCode::Esc => {
                if !view.filter.is_empty() {
                    view.filter.clear();
                    view.selected = 0;
                    return DialogKey::Handled;
                }
                if let Some(action) = view.on_escape.clone() {
                    return self.run(Some(action));
                }
                self.stack.pop();
                // Claude Code rebuilds the screen below, so its cursor
                // starts back at the top.
                if let Some(parent) = self.stack.last_mut()
                    && parent.route == Route::McpList
                {
                    parent.selected = 0;
                }
                return if self.stack.is_empty() {
                    DialogKey::Close
                } else {
                    DialogKey::Handled
                };
            }
            KeyCode::Char('c' | 'd') if modifiers.contains(KeyModifiers::CONTROL) => {
                return DialogKey::Close;
            }
            KeyCode::Up | KeyCode::BackTab if count > 0 => {
                view.selected = (view.selected + count - 1) % count;
            }
            KeyCode::Down | KeyCode::Tab if count > 0 => {
                view.selected = (view.selected + 1) % count;
            }
            KeyCode::Char('k') if !view.searchable && count > 0 => {
                view.selected = (view.selected + count - 1) % count;
            }
            KeyCode::Char('j') if !view.searchable && count > 0 => {
                view.selected = (view.selected + 1) % count;
            }
            KeyCode::PageUp => view.selected = view.selected.saturating_sub(10),
            KeyCode::PageDown if count > 0 => view.selected = (view.selected + 10).min(count - 1),
            KeyCode::Home => view.selected = 0,
            KeyCode::End => view.selected = count.saturating_sub(1),
            KeyCode::Enter => {
                let action = visible
                    .get(view.selected)
                    .and_then(|&index| view.items[index].action.clone());
                return self.run(action);
            }
            // Claude Code numbers a server's actions; a digit runs one.
            KeyCode::Char(digit @ '1'..='9') if view.numbered => {
                let position = digit as usize - '1' as usize;
                let action = visible
                    .get(position)
                    .and_then(|&index| view.items[index].action.clone());
                return self.run(action);
            }
            KeyCode::Char(' ') if view.route == Route::Skills => {
                let action = visible
                    .get(view.selected)
                    .and_then(|&index| view.items[index].action.clone());
                return self.run(action);
            }
            KeyCode::Backspace if view.searchable => {
                view.filter.pop();
                view.selected = 0;
            }
            KeyCode::Char('t')
                if typing && view.route == Route::Skills && view.filter.is_empty() =>
            {
                if let Some(skills) = self.skills.as_mut() {
                    skills.sort_by_tokens = !skills.sort_by_tokens;
                }
                self.rebuild();
            }
            // `/` only focuses search in Claude Code; typing already does.
            KeyCode::Char('/')
                if view.searchable
                    && view.filter.is_empty()
                    && view.route != Route::PluginAddMarketplace => {}
            KeyCode::Char(ch) if typing && view.searchable => {
                view.filter.push(ch);
                view.selected = 0;
            }
            _ => {}
        }
        DialogKey::Handled
    }

    pub(super) fn run(&mut self, action: Option<ItemAction>) -> DialogKey {
        match action {
            None => DialogKey::Handled,
            Some(ItemAction::Close) => DialogKey::Close,
            Some(ItemAction::Back) => {
                self.stack.pop();
                if self.stack.is_empty() {
                    DialogKey::Close
                } else {
                    DialogKey::Handled
                }
            }
            Some(ItemAction::Open(route)) => {
                let view = self.build(&route);
                self.stack.push(view);
                DialogKey::Handled
            }
            Some(ItemAction::Mcp(args)) => {
                if self.pending_mcp.is_some() {
                    return DialogKey::Handled;
                }
                let server = args.get(1).map_or("", String::as_str);
                // Claude Code swaps the page for a progress line.
                self.status = Some(match args.first().map(String::as_str) {
                    Some("reconnect") => format!(
                        "Reconnecting to {server} · Restarting MCP server process. This may take a few moments."
                    ),
                    Some("authenticate") => format!(
                        "Authenticating with {server}… A browser window will open for authentication."
                    ),
                    Some("clear-auth") => format!("Clearing authentication for {server}…"),
                    Some("enable") => format!("Enabling {server}…"),
                    Some("approve" | "approve-all") => format!("Starting {server}…"),
                    Some("reject") => format!("Skipping {server}…"),
                    _ => format!("Disabling {server}…"),
                });
                self.pending_mcp = Some(args.clone());
                DialogKey::Mcp(args)
            }
            Some(ItemAction::Rewind(checkpoint_id, mode)) => {
                self.pending_rewind = true;
                self.status = Some("Restoring checkpoint…".to_string());
                DialogKey::Rewind {
                    checkpoint_id,
                    mode,
                }
            }
            Some(ItemAction::Plugin(args)) => {
                if let Some(plugin) = &self.plugin
                    && !plugin.start(args)
                {
                    self.status = Some("Plugin registry is busy; wait and retry.".into());
                    return DialogKey::Handled;
                }
                self.status = None;
                self.pop_to_root();
                self.rebuild();
                DialogKey::Handled
            }
            Some(ItemAction::CycleSkill(name)) => {
                if let Some(skills) = self.skills.as_mut() {
                    let next = crate::skill_overrides::mode(&skills.current, &name).next();
                    skills.current.insert(name, next);
                }
                self.rebuild();
                DialogKey::Handled
            }
        }
    }

    pub(crate) fn paste_plugin_source(&mut self, text: &str) -> bool {
        let Some(view) = self
            .stack
            .last_mut()
            .filter(|view| view.route == Route::PluginAddMarketplace)
        else {
            return false;
        };
        view.filter.push_str(&single_line(text));
        true
    }

    fn handle_plugin_key(&mut self, code: KeyCode) -> bool {
        let Some(view) = self.stack.last_mut() else {
            return false;
        };
        if matches!(&view.route, Route::Plugin(tab) if tab == "errors") {
            let next = match code {
                KeyCode::Up | KeyCode::BackTab => Some(view.body_scroll.saturating_sub(1)),
                KeyCode::Down | KeyCode::Tab => Some(view.body_scroll.saturating_add(1)),
                KeyCode::PageUp => Some(view.body_scroll.saturating_sub(10)),
                KeyCode::PageDown => Some(view.body_scroll.saturating_add(10)),
                KeyCode::Home => Some(0),
                KeyCode::End => Some(view.body.len()),
                _ => None,
            };
            if let Some(next) = next {
                view.body_scroll = next.min(view.body.len().saturating_sub(1));
                return true;
            }
        }
        if let Route::Plugin(tab) = &view.route
            && matches!(code, KeyCode::Left | KeyCode::Right)
        {
            let tabs = ["discover", "installed", "marketplaces", "errors"];
            let index = tabs.iter().position(|key| key == tab).unwrap_or(0);
            let index = (index + if code == KeyCode::Left { 3 } else { 1 }) % 4;
            self.stack = vec![self.plugin_view(&Route::Plugin(tabs[index].into()))];
            return true;
        }
        if view.route == Route::PluginAddMarketplace && code == KeyCode::Enter {
            let source = view.filter.trim().to_string();
            if !source.is_empty() {
                self.run(Some(ItemAction::Plugin(vec![
                    "marketplace".into(),
                    "add".into(),
                    source,
                ])));
            }
            return true;
        }
        false
    }
}
