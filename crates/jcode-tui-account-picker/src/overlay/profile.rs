// Purpose: Summarize picker allocations, selection and visible commands as JSON.
// Invariants: Account for prompt capacity and visibility without including the prompt input in the profile.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay/profile.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay/profile.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// └── crates/jcode-tui-account-picker/src/overlay_prompt_tests.rs
use super::*;

impl AccountPicker {
    pub fn debug_memory_profile(&self) -> serde_json::Value {
        let items_estimate_bytes: usize = self.items.iter().map(estimate_item_bytes).sum();
        let filtered_estimate_bytes = self.filtered.capacity() * std::mem::size_of::<usize>();
        let filter_bytes = self.filter.capacity();
        let title_bytes = self.title.capacity();
        let summary_estimate_bytes = self
            .summary
            .as_ref()
            .map(estimate_summary_bytes)
            .unwrap_or(0);
        let prompt_estimate_bytes = self.prompt_estimate_bytes();
        let total_estimate_bytes = prompt_estimate_bytes
            + items_estimate_bytes
            + filtered_estimate_bytes
            + filter_bytes
            + title_bytes
            + summary_estimate_bytes;

        serde_json::json!({
            "items_count": self.items.len(),
            "filtered_count": self.filtered.len(),
            "selected": self.selected,
            "view": self.view_name(),
            "visible_items": self.filtered.iter().map(|index| {
                let item = &self.items[*index];
                serde_json::json!({
                    "provider_id": item.provider_id,
                    "title": item.title,
                    "command": format!("{:?}", item.command),
                })
            }).collect::<Vec<_>>(),
            "prompt_open": self.prompt_is_open(),
            "prompt_estimate_bytes": prompt_estimate_bytes,
            "title_bytes": title_bytes,
            "filter_bytes": filter_bytes,
            "summary_estimate_bytes": summary_estimate_bytes,
            "items_estimate_bytes": items_estimate_bytes,
            "filtered_estimate_bytes": filtered_estimate_bytes,
            "total_estimate_bytes": total_estimate_bytes,
        })
    }
}

fn estimate_optional_string_bytes(value: &Option<String>) -> usize {
    value.as_ref().map(|value| value.capacity()).unwrap_or(0)
}

fn estimate_command_bytes(command: &AccountPickerCommand) -> usize {
    match command {
        AccountPickerCommand::SubmitInput(value) => value.capacity(),
        AccountPickerCommand::OpenAccountCenter { provider_filter }
        | AccountPickerCommand::OpenAddReplaceFlow { provider_filter } => {
            estimate_optional_string_bytes(provider_filter)
        }
        AccountPickerCommand::PromptValue {
            prompt,
            command_prefix,
            empty_value,
            status_notice,
        } => {
            prompt.capacity()
                + command_prefix.capacity()
                + estimate_optional_string_bytes(empty_value)
                + status_notice.capacity()
        }
        AccountPickerCommand::Switch { label, .. }
        | AccountPickerCommand::SetDefault { label, .. }
        | AccountPickerCommand::Replace { label, .. }
        | AccountPickerCommand::Login { label, .. }
        | AccountPickerCommand::Rename { label, .. }
        | AccountPickerCommand::Remove { label, .. }
        | AccountPickerCommand::ClaudeCodeCli { label, .. } => label.capacity(),
        AccountPickerCommand::PromptNew { .. }
        | AccountPickerCommand::Unpin { .. }
        | AccountPickerCommand::ToggleFailover
        | AccountPickerCommand::OpenProviderSettings => 0,
    }
}

fn estimate_item_bytes(item: &AccountPickerItem) -> usize {
    item.provider_id.capacity()
        + item.provider_label.capacity()
        + item.title.capacity()
        + item.subtitle.capacity()
        + item.details.capacity() * std::mem::size_of::<(String, String)>()
        + item
            .details
            .iter()
            .map(|(label, value)| label.capacity() + value.capacity())
            .sum::<usize>()
        + estimate_command_bytes(&item.command)
}

fn estimate_summary_bytes(summary: &AccountPickerSummary) -> usize {
    estimate_optional_string_bytes(&summary.default_provider)
        + estimate_optional_string_bytes(&summary.default_model)
}
