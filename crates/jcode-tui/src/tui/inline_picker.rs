// Purpose: Represent model, account, login and usage choices, navigation columns and effort selection.
// Invariants: Keep route selection in bounds and clear scoped restoration only when the user changes a route.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// └── crates/jcode-tui/src/tui/usage_overlay.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/state.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_inline_claude.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/display_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/debug_picker_state.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/filter_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_request.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_sources.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/mod_picker_memory.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/tui_text_filter.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/hints.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/model_suggestions.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_columns.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_rows.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/profile_sources.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive_tests/hints.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
mod schema;
pub use schema::{InlineInteractiveLayout, InlineInteractiveSchema, PickerKind};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineViewState {
    pub title: String,
    pub status: Option<String>,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum InlineUiStateRef<'a> {
    View(&'a InlineViewState),
    Interactive(&'a InlineInteractiveState),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountPickerAction {
    /// Use this saved account in this window (pins the session).
    Switch {
        provider_id: String,
        label: String,
    },
    /// Make this saved account the default for new windows.
    SetDefault {
        provider_id: String,
        label: String,
    },
    Add {
        provider_id: String,
    },
    Replace {
        provider_id: String,
        label: String,
    },
    OpenCenter {
        provider_filter: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentModelTarget {
    Swarm,
    Review,
    Judge,
    Memory,
    Ambient,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerAction {
    Model,
    Account(AccountPickerAction),
    Login(crate::provider_catalog::LoginProviderDescriptor),
    /// Prompt to paste any API key and auto-detect the provider from its prefix.
    AutoApiKey,
    /// Expand the collapsed `/login` starter list to show all remaining providers.
    ExpandLoginProviders,
    /// Native SSH actions never dispatch through laptop-local authentication.
    RemoteLogin {
        provider: &'static str,
        import: bool,
    },
    /// Explicit remote import offer/consent, never a local authentication action.
    RemoteImportDecision {
        accept: bool,
    },
    Logout(crate::provider_catalog::LoginProviderDescriptor),
    LogoutAll,
    Usage {
        id: String,
        title: String,
        subtitle: String,
        status: crate::tui::usage_overlay::UsageOverlayStatus,
        detail_lines: Vec<String>,
    },
    AgentTarget(AgentModelTarget),
    AgentProfiles,
    AgentProfileChoice(Option<String>),
    AgentProfileSource(String),
    AgentProfileApply(String),
    AgentProfileCancel,
    AgentModelChoice {
        target: AgentModelTarget,
        clear_override: bool,
    },
    SubagentModelChoice {
        inherit: bool,
    },
}

/// Unified inline picker with three columns.
#[derive(Debug, Clone)]
pub struct InlineInteractiveState {
    /// Which inline picker is currently active.
    pub kind: PickerKind,
    /// All visible picker entries and their available actions/options.
    pub entries: Vec<PickerEntry>,
    /// Filtered indices into `entries`.
    pub filtered: Vec<usize>,
    /// Selected row in filtered list
    pub selected: usize,
    /// Active column: 0=primary item, 1=secondary option, 2=tertiary option.
    pub column: usize,
    /// Filter text applied to the picker kind's searchable text.
    pub filter: String,
    /// Preview mode: picker is visible but input stays in main text box
    pub preview: bool,
    /// Routes an `@provider` scope switched, as (entry index, route the user
    /// had before). Restored when the scope no longer applies, so a temporary
    /// filter never changes where a later unscoped selection goes.
    pub scoped_route_restore: Vec<(usize, usize)>,
    /// Set while the `/model` picker shows the reasoning-level step for one
    /// model. The entries are then one row per level, and the model list is
    /// kept here so Esc can return to it unchanged.
    pub effort_step: Option<Box<ModelEffortStep>>,
}

/// Second step of the `/model` picker: choose a reasoning level for `model`.
#[derive(Debug, Clone)]
pub struct ModelEffortStep {
    /// The model row that was picked, with its chosen route selected.
    pub model: PickerEntry,
    /// The model list as it was, restored on Esc.
    pub parent: InlineInteractiveState,
    /// Opened by the save-default key: Enter saves model + level as the
    /// default instead of switching.
    pub save_default: bool,
    pub parent_needs_refresh: bool,
}

impl InlineInteractiveState {
    /// The user picked route `option` for entry `index` by hand. Their choice
    /// replaces any route a scope switched for it, so clearing the scope
    /// keeps it instead of restoring the older route. A key press that leaves
    /// the route where it was (nothing else in scope to move to) is not a
    /// choice, so the saved route is kept.
    pub fn choose_route(&mut self, index: usize, option: usize) {
        if let Some(entry) = self.entries.get_mut(index)
            && option < entry.options.len()
            && option != entry.selected_option
        {
            entry.selected_option = option;
            self.scoped_route_restore.retain(|(i, _)| *i != index);
        }
    }
}

impl InlineInteractiveState {
    pub fn is_agent_profile_sources(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.action, PickerAction::AgentProfileApply(_)))
    }

    pub fn schema(&self) -> InlineInteractiveSchema {
        if self.is_agent_profile_sources()
            || self
                .entries
                .iter()
                .any(|entry| matches!(entry.action, PickerAction::AgentProfileChoice(_)))
        {
            InlineInteractiveSchema {
                layout: InlineInteractiveLayout::ThreeColumn,
                primary_label: "INSTRUCTION PROFILE [SESSION]",
                secondary_label: "SCOPE",
                secondary_preview_label: "SCOPE",
                tertiary_label: "DETAIL",
                preview_submit_hint: "  ↵ choose",
                active_submit_hint: "  ↑↓ ↵ apply · Esc cancel",
                shows_default_shortcut_hint: false,
                preview_activation_column: 0,
            }
        } else if self.is_agent_target_picker() {
            InlineInteractiveSchema {
                layout: InlineInteractiveLayout::ThreeColumn,
                primary_label: "TARGET",
                secondary_label: "MODEL",
                secondary_preview_label: "MODEL",
                tertiary_label: "CONFIG",
                preview_submit_hint: "  ↵ open",
                active_submit_hint: "  ↑↓ ←→ ↵ Esc",
                shows_default_shortcut_hint: false,
                preview_activation_column: 2,
            }
        } else {
            self.kind.schema()
        }
    }

    pub fn selected_entry_index(&self) -> Option<usize> {
        self.filtered.get(self.selected).copied()
    }

    pub fn selected_entry(&self) -> Option<&PickerEntry> {
        self.selected_entry_index()
            .and_then(|index| self.entries.get(index))
    }

    pub fn selected_entry_mut(&mut self) -> Option<&mut PickerEntry> {
        self.selected_entry_index()
            .and_then(|index| self.entries.get_mut(index))
    }

    pub fn is_agent_target_picker(&self) -> bool {
        self.kind == PickerKind::Model
            && !self.entries.is_empty()
            && self.entries.iter().all(|entry| {
                matches!(
                    entry.action,
                    PickerAction::AgentTarget(_) | PickerAction::AgentProfiles
                )
            })
    }

    pub fn uses_compact_navigation(&self) -> bool {
        self.schema().layout == InlineInteractiveLayout::Compact
    }

    pub fn preview_submit_hint(&self) -> &'static str {
        self.schema().preview_submit_hint
    }

    pub fn active_submit_hint(&self) -> &'static str {
        self.schema().active_submit_hint
    }

    pub fn preview_activation_column(&self) -> usize {
        self.schema().preview_activation_column
    }

    pub fn max_navigable_column(&self) -> usize {
        match self.schema().layout {
            InlineInteractiveLayout::Compact => 0,
            InlineInteractiveLayout::ThreeColumn => 2,
        }
    }

    pub fn header_layout(&self, preview: bool) -> ([&'static str; 3], [usize; 3]) {
        if self.uses_compact_navigation() {
            (
                [self.primary_label(), self.secondary_label(preview), ""],
                [0, 0, 0],
            )
        } else if preview {
            (
                [
                    self.secondary_label(true),
                    self.primary_label(),
                    self.tertiary_label(),
                ],
                [1, 0, 2],
            )
        } else {
            (
                [
                    self.primary_label(),
                    self.secondary_label(false),
                    self.tertiary_label(),
                ],
                [0, 1, 2],
            )
        }
    }

    pub fn primary_label(&self) -> &'static str {
        self.schema().primary_label
    }

    pub fn secondary_label(&self, preview: bool) -> &'static str {
        let schema = self.schema();
        if preview {
            schema.secondary_preview_label
        } else {
            schema.secondary_label
        }
    }

    pub fn tertiary_label(&self) -> &'static str {
        self.schema().tertiary_label
    }

    pub fn shows_default_shortcut_hint(&self) -> bool {
        self.schema().shows_default_shortcut_hint
    }
}

/// A reusable picker entry with one or more available actions/options.
#[derive(Debug, Clone)]
pub struct PickerEntry {
    pub name: String,
    pub options: Vec<PickerOption>,
    pub action: PickerAction,
    pub selected_option: usize,
    pub is_current: bool,
    pub is_default: bool,
    pub is_favorite: bool,
    pub recommended: bool,
    /// Model recommendation rank, or effective account priority in /account.
    /// usize::MAX means no ranked account metadata (e.g. management actions).
    pub recommendation_rank: usize,
    pub usage_score: u32,
    pub old: bool,
    /// Human-readable created date (e.g. "Jan 2026") for OpenRouter models
    pub created_date: Option<String>,
    pub effort: Option<String>,
}

impl PickerEntry {
    pub fn account_pool_key(&self) -> Option<String> {
        match &self.action {
            PickerAction::Account(AccountPickerAction::Switch { provider_id, label }) => Some(
                crate::auth::account_pool::account_key(provider_id, Some(label)),
            ),
            PickerAction::Login(provider)
                if !matches!(
                    provider.target,
                    crate::provider_catalog::LoginProviderTarget::AutoImport
                ) =>
            {
                Some(provider.id.to_string())
            }
            _ => None,
        }
    }

    pub fn account_priority(&self) -> Option<u32> {
        self.account_pool_key()?;
        u32::try_from(self.recommendation_rank).ok()
    }

    pub fn active_option(&self) -> Option<&PickerOption> {
        self.options.get(self.selected_option)
    }

    pub fn active_option_mut(&mut self) -> Option<&mut PickerOption> {
        self.options.get_mut(self.selected_option)
    }

    pub fn option_count(&self) -> usize {
        self.options.len()
    }

    pub fn account_state_label(&self) -> Option<&'static str> {
        match &self.action {
            PickerAction::Account(AccountPickerAction::Switch { .. }) => {
                // Scope badge for a saved account row.
                Some(match self.options.first().map(|o| o.api_method.as_str()) {
                    Some("pinned · this window") => "pinned · this window",
                    Some("this window · default") => "this window · default",
                    Some("this window") => "this window",
                    Some("default") => "default",
                    _ if self.is_current => "this window",
                    _ => "saved",
                })
            }
            PickerAction::Account(AccountPickerAction::SetDefault { .. }) => Some("default"),
            PickerAction::Account(AccountPickerAction::Add { .. }) => Some("add"),
            PickerAction::Account(AccountPickerAction::Replace { .. }) => Some("replace"),
            PickerAction::Account(AccountPickerAction::OpenCenter { .. }) => Some("manage"),
            _ => None,
        }
    }
}

/// A single available option for a picker entry.
#[derive(Debug, Clone)]
pub struct PickerOption {
    pub provider: String,
    pub api_method: String,
    pub available: bool,
    pub detail: String,
    pub estimated_reference_cost_micros: Option<u64>,
}
