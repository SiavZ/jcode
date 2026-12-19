// Purpose: Rebuild routed dialog pages from refreshed MCP, plugin, skill and task data.
// Invariants: Retain filters and task selection by identity, drop vanished routes and save skill overrides only on change.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-tui/src/tui/dialog_mcp.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// └── crates/jcode-tui/src/tui/dialog_tests.rs
use super::*;

impl Dialog {
    /// `/mcp` before the daemon replied.
    pub fn mcp_loading() -> Self {
        Self {
            stack: vec![View::new(Route::McpList, "Manage MCP servers")],
            mcp: None,
            skills: None,
            plugin: None,
            rewind: None,
            ask: None,
            tasks: None,
            pending_rewind: false,
            status: Some("Loading MCP servers…".to_string()),
            pending_mcp: None,
        }
    }

    pub fn skills(rows: Vec<SkillRow>, overrides: SkillOverrides) -> Self {
        let mut dialog = Self {
            stack: Vec::new(),
            mcp: None,
            skills: Some(SkillsState {
                rows,
                saved: overrides.clone(),
                current: overrides,
                sort_by_tokens: false,
            }),
            plugin: None,
            rewind: None,
            ask: None,
            tasks: None,
            pending_rewind: false,
            status: None,
            pending_mcp: None,
        };
        dialog.stack.push(dialog.build(&Route::Skills));
        dialog
    }

    /// Open the `/mcp` dialog on one server's page, e.g. the approval prompt.
    pub fn mcp_at_server(data: Value, server: &str) -> Self {
        let mut dialog = Self::mcp_loading();
        dialog.set_mcp(data);
        dialog.open_server(server);
        dialog
    }

    /// Show `server`'s page on top of the server list.
    pub fn open_server(&mut self, server: &str) {
        self.pop_to_root();
        let view = self.build(&Route::McpServer(server.to_string()));
        if !view.title.is_empty() {
            self.stack.push(view);
        }
    }

    pub fn is_mcp(&self) -> bool {
        self.plugin.is_none()
            && self.skills.is_none()
            && self.rewind.is_none()
            && self.ask.is_none()
            && self.tasks.is_none()
    }

    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
    }

    /// New daemon snapshot: rebuild every open view, dropping views whose
    /// server or tool disappeared, and keep each view's selection and filter.
    pub fn set_mcp(&mut self, data: Value) {
        self.mcp = Some(data);
        self.status = None;
        self.rebuild();
    }

    /// Back to the server list (after enable/disable, like Claude Code).
    pub fn pop_to_root(&mut self) {
        self.stack.truncate(1);
    }

    /// Persist `/skills` changes. Returns the message to show for a `/skills`
    /// dialog: what was saved, a failure, or `No changes`.
    pub fn finish(&self) -> Option<String> {
        let skills = self.skills.as_ref()?;
        let changed = skills
            .rows
            .iter()
            .filter(|row| {
                crate::skill_overrides::mode(&skills.saved, &row.name)
                    != crate::skill_overrides::mode(&skills.current, &row.name)
            })
            .count();
        // Claude Code reports a no-op close too.
        if changed == 0 {
            return Some("No changes".to_string());
        }
        Some(match crate::skill_overrides::save(&skills.current) {
            Ok(()) => format!(
                "Updated {changed} skill override{}",
                if changed == 1 { "" } else { "s" }
            ),
            Err(error) => format!("Failed to save skill overrides: {error}"),
        })
    }

    /// `label · meta · meta` for each item of the top view.
    #[cfg(test)]
    pub fn item_summaries(&self) -> Vec<String> {
        self.stack.last().map_or_else(Vec::new, |view| {
            view.items
                .iter()
                .map(|item| {
                    std::iter::once(item.label.as_str())
                        .chain(
                            item.meta
                                .iter()
                                .map(String::as_str)
                                .filter(|m| !m.is_empty()),
                        )
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .collect()
        })
    }

    pub(super) fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.stack);
        for view in old {
            let mut fresh = self.build(&view.route);
            if fresh.title.is_empty() {
                break;
            }
            // Task rows reorder as shells start and finish: follow the task.
            let followed = (fresh.route == Route::Tasks)
                .then(|| view.visible().get(view.selected).copied())
                .flatten()
                .and_then(|index| view.items[index].action.clone());
            fresh.filter = view.filter;
            let visible = fresh.visible();
            fresh.selected = followed
                .and_then(|action| {
                    visible
                        .iter()
                        .position(|&index| fresh.items[index].action.as_ref() == Some(&action))
                })
                .unwrap_or_else(|| view.selected.min(visible.len().saturating_sub(1)));
            self.stack.push(fresh);
        }
    }

    /// Build a view from current data. An empty title means the route's
    /// server or tool no longer exists.
    pub(super) fn build(&self, route: &Route) -> View {
        match route {
            Route::Plugin(_)
            | Route::PluginDetail(..)
            | Route::PluginConfirm(_)
            | Route::PluginAddMarketplace => self.plugin_view(route),
            Route::Skills => self.skills_view(),
            Route::RewindList => self.rewind_list_view(),
            Route::RewindModes(id) => self.rewind_modes_view(id),
            Route::AskUser => self.ask_view(),
            Route::Tasks => self.tasks_list_view(),
            Route::TaskShell(id) => self.task_shell_view(id),
            Route::TaskAgent(id) => self.task_agent_view(id),
            Route::TaskProvider(id) => self.task_provider_view(id),
            Route::McpList => self.mcp_list_view(),
            Route::McpServer(name) => self
                .mcp_server(name)
                .map_or_else(|| View::new(route.clone(), ""), mcp_server_view),
            Route::McpTools(name) => self
                .mcp_server(name)
                .map_or_else(|| View::new(route.clone(), ""), mcp_tools_view),
            Route::McpTool(server, tool) => self
                .mcp_server(server)
                .and_then(|s| {
                    s["tools"]
                        .as_array()?
                        .iter()
                        .find(|t| t["name"] == tool.as_str())
                        .map(|t| mcp_tool_view(server, t))
                })
                .unwrap_or_else(|| View::new(route.clone(), "")),
        }
    }

    fn mcp_servers(&self) -> &[Value] {
        self.mcp
            .as_ref()
            .and_then(|data| data["servers"].as_array())
            .map_or(&[], Vec::as_slice)
    }

    fn mcp_server(&self, name: &str) -> Option<&Value> {
        self.mcp_servers().iter().find(|s| s["name"] == name)
    }

    fn mcp_list_view(&self) -> View {
        let mut view = View::new(Route::McpList, "Manage MCP servers");
        let servers = self.mcp_servers();
        if self.mcp.is_none() {
            return view;
        }
        view.subtitle = format!(
            "{} server{}",
            servers.len(),
            if servers.len() == 1 { "" } else { "s" }
        );
        view.empty = "No MCP servers configured. Add servers to ~/.jcode/mcp.json or the \
                      project's .mcp.json (Claude Code's ~/.claude.json is read too), then \
                      reopen /mcp."
            .to_string();
        // Claude Code's group order, servers sorted by name within each.
        let order = ["project", "local", "user", "dynamic"];
        let mut sorted: Vec<&Value> = servers.iter().collect();
        sorted.sort_by_key(|s| {
            let rank = order
                .iter()
                .position(|scope| *scope == scope_of(s))
                .unwrap_or(order.len());
            (rank, str_of(s, "name").to_string())
        });
        for server in sorted {
            let location = str_of(server, "config_location");
            let group = match scope_of(server) {
                "project" => format!("Project MCPs ({location})"),
                "local" => format!("Local MCPs ({location})"),
                "user" => format!("User MCPs ({location})"),
                _ => "Built-in MCPs (always available)".to_string(),
            };
            let (tone, meta) = server_status(server);
            view.items.push(Item {
                group: Some(group),
                icon: Some(tone),
                label: str_of(server, "name").to_string(),
                meta: vec![meta],
                search_text: String::new(),
                action: Some(ItemAction::Open(Route::McpServer(
                    str_of(server, "name").to_string(),
                ))),
            });
        }
        if servers.iter().any(|s| s["status"] == "failed") {
            view.notes
                .push("※ Run jcode --trace to see error logs".to_string());
        }
        view.notes.push(format!("{MCP_DOCS_URL} for help"));
        view
    }

    fn skills_view(&self) -> View {
        let mut view = View::new(Route::Skills, "Skills");
        let Some(skills) = self.skills.as_ref() else {
            return view;
        };
        view.searchable = true;
        view.empty = "No skills found. Create skills in .jcode/skills/ or ~/.jcode/skills/ \
                      (~/.claude/skills/ and ~/.agents/skills/ are read too)."
            .to_string();
        let mut rows: Vec<&SkillRow> = skills.rows.iter().collect();
        if skills.sort_by_tokens {
            rows.sort_by(|a, b| {
                skill_tokens(b)
                    .cmp(&skill_tokens(a))
                    .then_with(|| a.name.cmp(&b.name))
            });
        } else {
            rows.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.cmp(&b.name)));
        }
        for row in rows {
            let mode = if row.author_user_only {
                SkillMode::UserInvocableOnly
            } else if row.source == "plugin" {
                SkillMode::On
            } else {
                crate::skill_overrides::mode(&skills.current, &row.name)
            };
            let word = match mode {
                SkillMode::On | SkillMode::Off => "",
                SkillMode::NameOnly => "name-only",
                SkillMode::UserInvocableOnly => "user-only",
            };
            // Claude Code: plugin skills are managed with the plugin, not here.
            let plugin_locked = row.source == "plugin" && !row.author_user_only;
            let mut meta = Vec::new();
            if row.author_user_only {
                meta.push("locked by author".to_string());
            } else if plugin_locked {
                meta.push("locked by plugin".to_string());
            }
            meta.extend(
                [
                    word.to_string(),
                    row.source.clone(),
                    format_tokens(skill_tokens(row)),
                ]
                .into_iter()
                .filter(|m| !m.is_empty()),
            );
            view.items.push(Item {
                group: None,
                icon: Some(if mode == SkillMode::Off {
                    Tone::Off
                } else {
                    Tone::Success
                }),
                label: row.name.clone(),
                meta,
                search_text: row.description.clone(),
                action: (!row.author_user_only && !plugin_locked)
                    .then(|| ItemAction::CycleSkill(row.name.clone())),
            });
        }
        if skills.rows.iter().any(|row| row.source == "plugin") {
            view.notes
                .push("Plugin skills are managed via Claude Code's /plugin".to_string());
        }
        view
    }

    /// New data: rebuild the open views, keeping their selection. A detail
    /// page whose task disappeared closes.
    pub fn set_tasks(&mut self, snapshot: TasksSnapshot) {
        if self.tasks.is_none() {
            return;
        }
        self.tasks = Some(snapshot);
        self.status = None;
        self.rebuild();
        if self.stack.is_empty() {
            self.stack.push(self.tasks_list_view());
        }
    }
}
