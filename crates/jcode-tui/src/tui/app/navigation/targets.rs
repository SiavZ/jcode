// Purpose: Activate inline images, collapsible swarm rows and links under the pointer.
// Invariants: Use rendered hit targets and let unmatched clicks continue through dispatch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/ui_prefs.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── crates/jcode-tui/src/tui/ui.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// └── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/markdown_clicks.rs
use super::*;

impl App {
    /// If a left-click landed on an inline image's `expand` badge or on the
    /// rendered image itself, cycle that image's size and return `true`.
    /// Returns `false` (so the click can fall through to link/selection
    /// handling) when neither was hit.
    pub(in crate::tui::app) fn try_cycle_image_expand_at(&mut self, column: u16, row: u16) -> bool {
        let centered = self.centered;
        let Some(image_id) = crate::tui::ui::inline_image_expand_target_from_screen(column, row)
            .or_else(|| {
                crate::tui::ui::inline_image_body_target_from_screen(column, row, centered)
            })
        else {
            return false;
        };
        // A collapsed tool-image label is also a show action. Honor it even
        // when the global image visibility preference was previously off.
        if !self.inline_images_visible {
            self.inline_images_visible = true;
            super::super::ui_prefs::save_inline_images_visible(true);
        }
        let level = self.cycle_image_expand(image_id);
        let size = match level {
            crate::tui::ui::inline_image_ui::ImageExpandLevel::Fit => "fit",
            crate::tui::ui::inline_image_ui::ImageExpandLevel::Large => "large",
            crate::tui::ui::inline_image_ui::ImageExpandLevel::Full => "full",
        };
        crate::tui::mermaid::set_mermaid_inline_expand_level(image_id, level as u8);
        if let Some(source) = crate::tui::mermaid::mermaid_source_for_hash(image_id) {
            let copied = super::super::helpers::copy_to_clipboard(&source);
            self.set_status_notice(if copied {
                format!("Image size: {size} · Mermaid code copied")
            } else {
                format!("Image size: {size} · Could not copy Mermaid code")
            });
        } else if let Some((media_type, data)) =
            crate::tui::ui::inline_image_ui::payload_for_copy(image_id)
        {
            let copied = super::super::helpers::copy_image_to_clipboard(&media_type, &data);
            self.set_status_notice(if copied {
                format!("Image size: {size} · Image copied")
            } else {
                format!("Image size: {size} · Could not copy image")
            });
        }
        true
    }

    /// Ctrl+wheel (also how terminals report a trackpad pinch) over an inline
    /// image steps its size one level without wrapping. Returns `false` when
    /// the pointer is not over an image so the wheel scrolls the chat instead.
    pub(in crate::tui::app) fn try_zoom_inline_image_at(
        &mut self,
        column: u16,
        row: u16,
        direction: i8,
    ) -> bool {
        use crate::tui::ui::inline_image_ui::ImageExpandLevel;
        let centered = self.centered;
        let Some(image_id) =
            crate::tui::ui::inline_image_body_target_from_screen(column, row, centered)
                .or_else(|| crate::tui::ui::inline_image_expand_target_from_screen(column, row))
        else {
            return false;
        };
        let current = self
            .expanded_images
            .get(&image_id)
            .copied()
            .unwrap_or_default();
        let next =
            ImageExpandLevel::from_index(crate::tui::mermaid::step_distinct_mermaid_inline_level(
                image_id,
                current as u8,
                direction,
            ));
        if next == current {
            return true;
        }
        if matches!(next, ImageExpandLevel::Fit) {
            self.expanded_images.remove(&image_id);
        } else {
            self.expanded_images.insert(image_id, next);
        }
        self.expanded_images_version = self.expanded_images_version.wrapping_add(1);
        crate::tui::mermaid::set_mermaid_inline_expand_level(image_id, next as u8);
        self.set_status_notice(match next {
            ImageExpandLevel::Fit => "Image size: fit",
            ImageExpandLevel::Large => "Image size: large",
            ImageExpandLevel::Full => "Image size: full",
        });
        true
    }

    /// If a left-click landed on a swarm notification's `▸ expand` /
    /// `▾ collapse` badge, toggle that notification between its tldr line and
    /// its full body. Returns `false` when the click was elsewhere.
    pub(in crate::tui::app) fn try_toggle_swarm_expand_at(
        &mut self,
        column: u16,
        row: u16,
    ) -> bool {
        let Some(msg_idx) = crate::tui::ui::swarm_expand_target_from_screen(column, row) else {
            return false;
        };
        let is_dm = |message: &DisplayMessage| {
            message.effective_role() == "swarm"
                && message
                    .title
                    .as_deref()
                    .is_some_and(|title| title.starts_with("DM from "))
        };
        if self.display_messages.get(msg_idx).is_some_and(is_dm) {
            let collapsed = crate::tui::ui::is_collapsed_agent_dm(&self.display_messages[msg_idx]);
            let same_state = |message: &DisplayMessage| {
                is_dm(message) && crate::tui::ui::is_collapsed_agent_dm(message) == collapsed
            };
            let mut start = msg_idx;
            while start > 0 && same_state(&self.display_messages[start - 1]) {
                start -= 1;
            }
            let mut end = msg_idx + 1;
            while end < self.display_messages.len() && same_state(&self.display_messages[end]) {
                end += 1;
            }
            let mut toggled = false;
            for index in start..end {
                toggled |= self.toggle_swarm_message_expand(index);
            }
            toggled
        } else {
            self.toggle_swarm_message_expand(msg_idx)
        }
    }

    /// Toggle the collapsed/expanded state of the swarm notification at
    /// transcript index `msg_idx`. Returns `true` when the message was a
    /// collapsible swarm card and its state changed.
    pub(in crate::tui::app) fn toggle_swarm_message_expand(&mut self, msg_idx: usize) -> bool {
        let Some(message) = self.display_messages.get(msg_idx) else {
            return false;
        };
        let oauth = crate::tui::ui::is_oauth_login_progress_card(message);
        if message.role != "swarm" && !oauth {
            return false;
        }
        let mut normalized = jcode_tui_messages::collapse_long_swarm_content(&message.content);
        if message
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("DM from "))
            && jcode_tui_messages::parse_collapsible_swarm_content(&normalized).is_none()
        {
            normalized = jcode_tui_messages::encode_collapsible_swarm_content(
                "Direct message",
                &message.content,
            );
        }
        let Some(toggled) = jcode_tui_messages::toggle_collapsible_swarm_content(&normalized)
        else {
            return false;
        };
        let expanded = jcode_tui_messages::parse_collapsible_swarm_content(&toggled)
            .map(|parsed| parsed.expanded)
            .unwrap_or(false);
        if !self.replace_display_message_content(msg_idx, toggled) {
            return false;
        }
        self.set_status_notice(if oauth && expanded {
            "Login details expanded"
        } else if oauth {
            "Login details collapsed"
        } else if expanded {
            "Swarm message expanded"
        } else {
            "Swarm message collapsed"
        });
        true
    }

    pub(in crate::tui::app) fn try_open_link_at(&mut self, column: u16, row: u16) -> bool {
        if let Some(index) = crate::tui::ui::oauth_login_link_message_from_screen(column, row)
            && let Some(message) = self.display_messages.get(index)
            && crate::tui::ui::is_oauth_login_progress_card(message)
            && let Some(parsed) =
                jcode_tui_messages::parse_collapsible_swarm_content(&message.content)
            && let Some(url) = parsed
                .body
                .lines()
                .find_map(|line| crate::tui::ui::parse_oauth_sign_in_link(line).map(|(_, url)| url))
        {
            let url = url.to_string();
            let opened = Self::open_auth_browser(&url);
            self.set_status_notice(if opened {
                "Sign-in browser launch requested"
            } else {
                "Could not open browser. Expand details to copy the URL."
            });
            return true;
        }
        let Some(target) = crate::tui::ui::link_target_from_screen_with_state(column, row, self)
        else {
            return false;
        };

        if self.try_open_repository_markdown_link(&target) {
            return true;
        }

        match super::super::helpers::open_path_or_url_detached(&target) {
            Ok(()) => self.set_status_notice(format!("Opened link: {}", target)),
            Err(e) => self.set_status_notice(format!("Failed to open link: {}", e)),
        }
        true
    }

    #[cfg(test)]
    pub(in crate::tui::app) fn try_open_link_at_with<F, E>(
        &mut self,
        column: u16,
        row: u16,
        mut open_url: F,
    ) -> bool
    where
        F: FnMut(&str) -> Result<(), E>,
        E: std::fmt::Display,
    {
        let Some(url) = crate::tui::ui::link_target_from_screen_with_state(column, row, self)
        else {
            return false;
        };

        match open_url(&url) {
            Ok(()) => self.set_status_notice(format!("Opened link: {}", url)),
            Err(e) => self.set_status_notice(format!("Failed to open link: {}", e)),
        }
        true
    }
}
