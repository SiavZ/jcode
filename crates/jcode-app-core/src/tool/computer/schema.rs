// Purpose: Expose a compact macOS action schema and deserialize inputs before running native work.
// Invariants: Keep advanced operations discoverable and surface blocking worker failures to the caller.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/computer/schema.rs
// ├── crates/jcode-app-core/src/tool/computer/mod.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/computer/schema.rs
// ├── crates/jcode-app-core/src/tool/computer/coverage_tests.rs
// ├── crates/jcode-app-core/src/tool/computer/mod.rs
// └── crates/jcode-app-core/src/tool/computer/tests.rs
use super::*;

#[async_trait]
impl Tool for ComputerTool {
    fn name(&self) -> &str {
        "macos_computer_use"
    }

    fn description(&self) -> &str {
        "Control the macOS desktop: see the screen (screenshot/ocr/ui tree), click and type \
         (visible coordinate input), act on UI elements in the BACKGROUND via Accessibility \
         (press/set_value, no cursor movement), manage apps and windows, use the clipboard, and \
         run AppleScript. Coordinates are in points (top-left origin). This is the user's live \
         machine: act only on the requested task (not proactively) and prefer BACKGROUND \
         AX/scripting over moving the cursor or stealing focus; click/type only when AX can't \
         reach the target. Call action='discover' with a category for the full action set. Run \
         action='setup' first if permissions are missing."
    }

    fn parameters_schema(&self) -> Value {
        // Progressive disclosure: only the common actions + discover are spelled
        // out here to keep always-on prompt cost low (~370 tokens). Advanced
        // actions and their params are returned by action="discover".
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "intent": crate::tool::intent_schema_property(),
                "action": {
                    "type": "string",
                    "description": "Common: screenshot, ocr, ui (see); click, type, key (visible input); \
                        press, set_value (BACKGROUND AX action on an `element` handle); find_element; \
                        run_applescript; setup, check_permissions; discover (load full action set). \
                        Many more actions (move, drag, scroll, window/app management, clipboard, \
                        select_menu, notify, ...) take the same fields; call discover for their params."
                },
                "category": {
                    "type": "string",
                    "enum": ["mouse","keyboard","observe","ax","windows","apps","clipboard","scripting","system","setup","all"],
                    "description": "For action='discover': which group to return full action specs for."
                },
                "x": { "type": "number", "description": "Screen X in points (top-left origin)." },
                "y": { "type": "number", "description": "Screen Y in points." },
                "text": { "type": "string", "description": "Text for type / set_clipboard / notify." },
                "keys": { "type": "string", "description": "Key chord, e.g. cmd+space, return, esc, ctrl+shift+t." },
                "app": { "type": "string", "description": "Target app/process name (AX, windows, scripting scope)." },
                "role": { "type": "string", "description": "AX role filter for find_element, e.g. AXButton." },
                "title": { "type": "string", "description": "AX title/label substring for find_element." },
                "value": { "type": "string", "description": "Value to match (find_element) or set (set_value)." },
                "element": {
                    "type": "object",
                    "description": "Element handle from find_element/ui: {app, path:[child indices]}. Used by press/set_value/get_value/perform_action.",
                    "properties": {
                        "app": { "type": "string" },
                        "path": { "type": "array", "items": { "type": "integer" } }
                    }
                },
                "script": { "type": "string", "description": "AppleScript (run_applescript) or JS (run_jxa) source." },
                "depth": { "type": "integer", "description": "Max AX tree depth for ui/find_element (default 12)." },
                "to_x": { "type": "number" },
                "to_y": { "type": "number" },
                "dx": { "type": "integer" },
                "dy": { "type": "integer" },
                "w": { "type": "number" },
                "h": { "type": "number" },
                "window_id": { "type": "integer", "description": "window_screenshot id (from list_windows)." },
                "menu_path": { "type": "array", "items": { "type": "string" }, "description": "select_menu path, e.g. [\"File\",\"Save\"]." },
                "ax_action": { "type": "string", "description": "perform_action AX action, e.g. AXShowMenu." },
                "contains": { "type": "string", "description": "wait_for: substring to await." },
                "timeout_ms": { "type": "integer" },
                "region": { "type": "array", "items": { "type": "number" }, "description": "ocr region [x,y,w,h]; omit for full screen." },
                "level": { "type": "number", "description": "set_brightness 0..1." },
                "dry_run": { "type": "boolean", "description": "Mutating actions: report intended action without doing it." }
            }
        })
    }

    async fn execute(&self, input: Value, _ctx: ToolContext) -> Result<ToolOutput> {
        let parsed: ComputerInput =
            serde_json::from_value(input).context("invalid `macos_computer_use` tool input")?;
        tokio::task::spawn_blocking(move || run(parsed))
            .await
            .context("macos_computer_use tool task panicked")?
    }
}
