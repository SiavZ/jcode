// Purpose: Reuse fresh model rows and install completed entries into the inline view.
// Invariants: Respect the cache signature and restore draft and selection when requested.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
use super::*;

impl App {
    pub(super) fn configure_subagent_model_picker(
        picker: &mut InlineInteractiveState,
        configured: Option<&str>,
    ) {
        picker.entries.retain(|entry| {
            !matches!(
                entry.action,
                PickerAction::SubagentModelChoice { inherit: true }
            )
        });
        for entry in &mut picker.entries {
            let spec = model_entry_saved_spec(entry);
            entry.action = PickerAction::SubagentModelChoice { inherit: false };
            entry.is_current = configured
                .is_some_and(|saved| saved == spec || saved == model_entry_base_name(entry));
            entry.is_default = false;
        }
        picker.entries.insert(
            0,
            PickerEntry {
                name: "inherit (current active model)".to_string(),
                options: vec![PickerOption {
                    provider: "session".to_string(),
                    api_method: "subagent_model".to_string(),
                    available: true,
                    detail: "use the current active model".to_string(),
                    estimated_reference_cost_micros: None,
                }],
                action: PickerAction::SubagentModelChoice { inherit: true },
                selected_option: 0,
                is_current: configured.is_none(),
                is_default: false,
                is_favorite: false,
                recommended: false,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            },
        );
        picker.filtered = (0..picker.entries.len()).collect();
        picker.selected = picker
            .entries
            .iter()
            .position(|entry| entry.is_current)
            .unwrap_or(0);
        picker.column = 0;
    }

    pub(super) fn open_cached_model_picker_if_fresh(
        &mut self,
        signature: &ModelPickerCacheSignature,
        picker_started: std::time::Instant,
        preserve_input: bool,
    ) -> bool {
        let Some(cache) = self.model_picker_cache.as_ref() else {
            return false;
        };
        if cache.signature != *signature {
            return false;
        }

        let entries = cache.entries.clone();
        let entry_count = entries.len();
        let route_count = cache.route_count;
        let model_count = cache.model_count;
        self.inline_view_state = None;
        self.inline_interactive_state = Some(InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entry_count).collect(),
            selected: model_picker_initial_selection(&entries),
            entries,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        });
        if !preserve_input {
            self.input.clear();
            self.cursor_pos = 0;
        }

        if jcode_env::var("JCODE_LOG_MODEL_PICKER_TIMING").is_ok() {
            crate::logging::info(&format!(
                "[TIMING] model_picker_open: cache_hit=true, remote={}, simplified={}, routes={}, models={}, entries={}, total={}ms",
                self.is_remote,
                crate::perf::tui_policy().simplified_model_picker,
                route_count,
                model_count,
                entry_count,
                picker_started.elapsed().as_millis(),
            ));
        }
        true
    }

    pub(super) fn should_cache_model_picker_entries(
        model_count: usize,
        route_count: usize,
    ) -> bool {
        // A single model/route result is commonly a startup fallback (for example, the
        // current model while the real provider catalog is still loading). Caching that
        // fallback makes `/model` look permanently collapsed to just the active model.
        model_count > 1 && route_count > 1
    }

    pub(super) fn simplified_model_routes_for_picker(
        &self,
        current_model: &str,
    ) -> Vec<crate::provider::ModelRoute> {
        crate::provider::simplified_model_routes_for_picker(
            self.provider.name(),
            current_model,
            self.provider.available_models_display(),
        )
    }

    pub(super) fn apply_built_model_picker(
        &mut self,
        cache_signature: ModelPickerCacheSignature,
        outcome: ModelPickerBuildOutcome,
        preserve_input: bool,
        cache_entries: bool,
    ) -> Vec<crate::provider::ModelRoute> {
        let (entries, model_count, routes) = match outcome {
            ModelPickerBuildOutcome::Empty => {
                self.inline_interactive_state = None;
                self.push_display_message(DisplayMessage::system(
                    crate::tui::app::model_context::no_models_available_message(self.is_remote),
                ));
                self.set_status_notice("No models available");
                return Vec::new();
            }
            ModelPickerBuildOutcome::Built {
                entries,
                model_count,
                routes,
            } => (entries, model_count, routes),
        };

        let previous_picker = self.inline_interactive_state.as_ref().and_then(|picker| {
            if picker.kind == PickerKind::Model {
                Some((
                    picker.preview,
                    picker.filter.clone(),
                    picker.selected,
                    picker.column,
                    picker.entries.iter().any(|entry| {
                        matches!(entry.action, PickerAction::SubagentModelChoice { .. })
                    }),
                ))
            } else {
                None
            }
        });
        let saved_input = if preserve_input {
            Some((self.input.clone(), self.cursor_pos))
        } else {
            None
        };

        self.inline_view_state = None;
        if cache_entries && Self::should_cache_model_picker_entries(model_count, routes.len()) {
            self.model_picker_cache = Some(ModelPickerCache {
                signature: cache_signature,
                entries: entries.clone(),
                route_count: routes.len(),
                model_count,
            });
        } else {
            self.model_picker_cache = None;
        }
        self.inline_interactive_state = Some(InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entries.len()).collect(),
            selected: model_picker_initial_selection(&entries),
            entries,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        });

        if let Some((preview, filter, selected, column, subagent_model)) = previous_picker
            && let Some(ref mut picker) = self.inline_interactive_state
        {
            if subagent_model {
                Self::configure_subagent_model_picker(
                    picker,
                    self.session.subagent_model.as_deref(),
                );
            }
            picker.preview = preview;
            picker.filter = filter;
            picker.selected = selected.min(picker.filtered.len().saturating_sub(1));
            picker.column = column.min(picker.max_navigable_column());
            Self::apply_inline_interactive_filter(picker);
        }

        if let Some((input, cursor_pos)) = saved_input {
            self.input = input;
            self.cursor_pos = cursor_pos;
        } else {
            self.input.clear();
            self.cursor_pos = 0;
        }
        routes
    }
}
