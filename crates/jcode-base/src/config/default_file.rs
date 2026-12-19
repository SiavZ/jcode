// Purpose: Assemble the commented configuration, substitute platform effort bindings and replace the target file.
// Invariants: Preserve template order and platform fallbacks. Parse the shipped example and its color overrides in tests.
// Outbound module/file tree:
// crates/jcode-base/src/config/default_file.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/default_file/client.rs
// ├── crates/jcode-base/src/config/default_file/providers.rs
// ├── crates/jcode-base/src/config/default_file/runtime.rs
// ├── crates/jcode-base/src/config/tools.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: toml [test]
// Inbound consuming file tree:
// crates/jcode-base/src/config/default_file.rs
// ├── crates/jcode-base/src/config.rs
// └── crates/jcode-base/src/config_tests/reload.rs
use super::*;
use std::path::PathBuf;

mod client;
mod providers;
mod runtime;

impl Config {
    /// Create a default config file with comments
    pub fn create_default_config_file() -> anyhow::Result<PathBuf> {
        let path = Self::path().ok_or_else(|| anyhow::anyhow!("No config path"))?;
        Self::replace_config_contents(path.clone(), &Self::default_config_file_contents())?;
        Ok(path)
    }

    /// The commented config template written by [`Self::create_default_config_file`].
    ///
    /// Exposed separately so tests can check that the template we ship actually
    /// parses and documents the options it claims to.
    pub fn default_config_file_contents() -> String {
        let default_content = [client::TEMPLATE, providers::TEMPLATE, runtime::TEMPLATE].concat();

        // Substitute platform-specific defaults from the keybinding registry.
        let p = jcode_config_types::KeybindingPlatform::current();
        let effort_increase =
            jcode_config_types::default_binding("effort_increase", p).unwrap_or("alt+right");
        let effort_decrease =
            jcode_config_types::default_binding("effort_decrease", p).unwrap_or("alt+left");
        default_content
            .replace("@EFFORT_INCREASE@", effort_increase)
            .replace("@EFFORT_DECREASE@", effort_decrease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped template is a hand-maintained string, so a typo in it ships
    /// a config file that jcode itself cannot read. Parse it here.
    #[test]
    fn default_config_template_parses() {
        let template = Config::default_config_file_contents();
        let config =
            toml::from_str::<Config>(&template).expect("the shipped config template must parse");
        assert_eq!(
            config.keybindings.scroll_to_bottom,
            jcode_config_types::KeybindingsConfig::default().scroll_to_bottom,
            "the template must list the scroll_to_bottom default"
        );
        assert!(config.tools.codemode);
        assert_eq!(config.compaction.reactive_threshold, 0.80);
        assert_eq!(config.compaction.reactive_threshold_tokens, 400_000);
        assert_eq!(config.compaction.proactive_floor, 0.40);
        assert_eq!(config.compaction.proactive_floor_tokens, 150_000);
        assert_eq!(
            config.provider.anthropic_reasoning_effort.as_deref(),
            Some("low")
        );
        assert_eq!(config.tools.mcp_tools, McpToolsMode::Auto);
        assert_eq!(config.tools.mcp_tools_token_threshold, 8_000);
        assert_eq!(config.tools.auto_background_timeout_ms, 3_000);
        assert_eq!(config.session.hibernation_idle_secs, 1800);
        assert!(
            config.display.show_thinking,
            "the shipped user config must request model reasoning"
        );
        assert_eq!(
            config.display.reasoning_display(),
            ReasoningDisplayMode::Full,
            "the shipped user config must keep the full reasoning trace visible"
        );
    }

    #[test]
    fn codemode_defaults_on_and_can_be_disabled() {
        assert!(ToolConfig::default().codemode);
        for contents in ["", "[tools]\n", "[tools]\ncodemode = true\n"] {
            let config: Config = toml::from_str(contents).unwrap();
            assert!(config.tools.codemode);
        }
        let disabled: Config = toml::from_str("[tools]\ncodemode = false\n").unwrap();
        assert!(!disabled.tools.codemode);
        let encoded = toml::to_string(&disabled).unwrap();
        let restored: Config = toml::from_str(&encoded).unwrap();
        assert!(!restored.tools.codemode);
    }

    #[test]
    fn session_hibernation_config_defaults_and_roundtrips() {
        let legacy: Config = toml::from_str("").unwrap();
        assert_eq!(legacy.session.hibernation_idle_secs, 1800);
        let disabled: Config = toml::from_str("[session]\nhibernation_idle_secs = 0\n").unwrap();
        assert_eq!(disabled.session.hibernation_idle_secs, 0);
        let encoded = toml::to_string(&disabled).unwrap();
        let restored: Config = toml::from_str(&encoded).unwrap();
        assert_eq!(restored.session.hibernation_idle_secs, 0);
        let exit: Config = toml::from_str("[session]\nhibernation_mode = \"exit\"\n").unwrap();
        assert_eq!(
            exit.session.hibernation_mode,
            jcode_config_types::HibernationMode::Exit
        );
    }

    /// Colors are only discoverable if the template mentions them, since most
    /// users read the generated config rather than the docs.
    #[test]
    fn default_config_template_documents_colors() {
        let template = Config::default_config_file_contents();
        assert!(
            template.contains("[display.colors]"),
            "the template should show how to configure colors"
        );
        assert!(
            template.contains("/colors"),
            "the template should point at the /colors command"
        );
    }

    /// Uncommenting the documented color example must actually work, which is
    /// the thing a user will literally do.
    #[test]
    fn documented_color_example_is_valid_when_uncommented() {
        let template = Config::default_config_file_contents();
        let start = template
            .find("# [display.colors]")
            .expect("template documents a colors section");
        let example: String = template[start..]
            .lines()
            .take_while(|line| line.starts_with("# ") || line == &"#")
            .map(|line| {
                format!(
                    "{}\n",
                    line.trim_start_matches("# ").trim_start_matches('#')
                )
            })
            .collect();

        let parsed: Config = toml::from_str(&example).expect("uncommented example must parse");
        assert!(
            !parsed.display.colors.is_empty(),
            "the example should set some colors, got {:?}",
            parsed.display.colors
        );
        for (role, value) in &parsed.display.colors {
            assert!(
                jcode_config_types::DisplayConfig::default()
                    .colors
                    .is_empty(),
                "colors should default to empty"
            );
            assert_eq!(value.len(), 7, "{role} example should be #rrggbb: {value}");
        }
    }
}
