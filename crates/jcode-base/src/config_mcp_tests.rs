// Purpose: Check TOML decoding and textual conversion of each supported MCP exposure mode.
// Invariants: Round-trip auto, eager, deferred and on-demand without changing their canonical spelling.
// Outbound module/file tree:
// crates/jcode-base/src/config_mcp_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/tools.rs
// └── external: toml [test]
use super::{Config, McpToolsMode};

#[test]
fn tool_config_deserializes_all_mcp_exposure_modes() {
    for (raw, expected) in [
        ("auto", McpToolsMode::Auto),
        ("eager", McpToolsMode::Eager),
        ("deferred", McpToolsMode::Deferred),
        ("on-demand", McpToolsMode::OnDemand),
    ] {
        let config: Config = toml::from_str(&format!("[tools]\nmcp_tools = \"{raw}\"\n"))
            .expect("valid MCP exposure mode");
        assert_eq!(config.tools.mcp_tools, expected);
        assert_eq!(McpToolsMode::parse(raw), Some(expected));
        assert_eq!(expected.as_str(), raw);
    }
}
