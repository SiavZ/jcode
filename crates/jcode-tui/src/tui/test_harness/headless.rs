// Purpose: Provide an in-memory cell buffer and a registry of named widget placements.
// Invariants: Guard cell access by bounds and clear stale placements between registrations.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/test_harness/headless.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/test_harness/headless.rs
// └── crates/jcode-tui/src/tui/test_harness.rs
use super::*;

// ============================================================================
// Headless Renderer
// ============================================================================

/// A headless rendering backend for CI/testing.
/// Renders to an in-memory buffer instead of a real terminal.
#[derive(Debug)]
pub struct HeadlessBuffer {
    width: u16,
    height: u16,
    cells: Vec<Vec<Cell>>,
}

/// A single cell in the headless buffer.
#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub char: char,
    pub fg: Option<String>,
    pub bg: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl HeadlessBuffer {
    /// Create a new headless buffer with the given dimensions.
    pub fn new(width: u16, height: u16) -> Self {
        let cells = vec![vec![Cell::default(); width as usize]; height as usize];
        Self {
            width,
            height,
            cells,
        }
    }

    /// Get the dimensions.
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// Resize the buffer.
    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
        self.cells = vec![vec![Cell::default(); width as usize]; height as usize];
    }

    /// Clear the buffer.
    pub fn clear(&mut self) {
        for row in &mut self.cells {
            for cell in row {
                *cell = Cell::default();
            }
        }
    }

    /// Set a cell.
    pub fn set(&mut self, x: u16, y: u16, cell: Cell) {
        if (x as usize) < self.width as usize && (y as usize) < self.height as usize {
            self.cells[y as usize][x as usize] = cell;
        }
    }

    /// Get a cell.
    pub fn get(&self, x: u16, y: u16) -> Option<&Cell> {
        self.cells.get(y as usize)?.get(x as usize)
    }

    /// Render to plain text (no styles).
    pub fn to_text(&self) -> String {
        self.cells
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| if c.char == '\0' { ' ' } else { c.char })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Get text from a rectangular region.
    pub fn get_region_text(&self, x: u16, y: u16, width: u16, height: u16) -> String {
        let mut lines = Vec::new();
        for row in y..(y + height).min(self.height) {
            let mut line = String::new();
            for col in x..(x + width).min(self.width) {
                if let Some(cell) = self.get(col, row) {
                    line.push(if cell.char == '\0' { ' ' } else { cell.char });
                }
            }
            lines.push(line);
        }
        lines.join("\n")
    }

    /// Search for text in the buffer.
    pub fn find_text(&self, needle: &str) -> Vec<(u16, u16)> {
        let mut results = Vec::new();
        let text = self.to_text();
        for (y, line) in text.lines().enumerate() {
            if let Some(x) = line.find(needle) {
                results.push((x as u16, y as u16));
            }
        }
        results
    }

    /// Check if text exists anywhere in the buffer.
    pub fn contains_text(&self, needle: &str) -> bool {
        !self.find_text(needle).is_empty()
    }
}

// ============================================================================
// Widget IDs (Stable Identifiers)
// ============================================================================

/// Stable widget identifiers for testing.
/// These IDs remain consistent across renders for reliable assertions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetId {
    // Main layout areas
    MessagesArea,
    InputArea,
    StatusLine,
    QueuedMessages,

    // Status line components
    Spinner,
    TokenCounter,
    ElapsedTime,
    ModelName,
    SessionName,

    // Input components
    InputText,
    InputCursor,
    InputHint,

    // Message components
    MessageUser(u32),
    MessageAssistant(u32),
    MessageSystem(u32),
    MessageTool(u32),

    // Scroll indicators
    ScrollUp,
    ScrollDown,
    ScrollPosition,

    // Popups/overlays
    CommandPalette,
    SessionPicker,
    HelpOverlay,
    ErrorBanner,
    ReloadBanner,
}

impl WidgetId {
    /// Get a string representation for assertions.
    pub fn as_str(&self) -> &'static str {
        match self {
            WidgetId::MessagesArea => "messages_area",
            WidgetId::InputArea => "input_area",
            WidgetId::StatusLine => "status_line",
            WidgetId::QueuedMessages => "queued_messages",
            WidgetId::Spinner => "spinner",
            WidgetId::TokenCounter => "token_counter",
            WidgetId::ElapsedTime => "elapsed_time",
            WidgetId::ModelName => "model_name",
            WidgetId::SessionName => "session_name",
            WidgetId::InputText => "input_text",
            WidgetId::InputCursor => "input_cursor",
            WidgetId::InputHint => "input_hint",
            WidgetId::MessageUser(_) => "message_user",
            WidgetId::MessageAssistant(_) => "message_assistant",
            WidgetId::MessageSystem(_) => "message_system",
            WidgetId::MessageTool(_) => "message_tool",
            WidgetId::ScrollUp => "scroll_up",
            WidgetId::ScrollDown => "scroll_down",
            WidgetId::ScrollPosition => "scroll_position",
            WidgetId::CommandPalette => "command_palette",
            WidgetId::SessionPicker => "session_picker",
            WidgetId::HelpOverlay => "help_overlay",
            WidgetId::ErrorBanner => "error_banner",
            WidgetId::ReloadBanner => "reload_banner",
        }
    }
}

/// Widget location information for testing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetInfo {
    pub id: WidgetId,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub visible: bool,
    pub focused: bool,
    pub text_content: Option<String>,
}

/// Registry of widget locations for the current frame.
#[derive(Debug, Default)]
pub struct WidgetRegistry {
    widgets: Vec<WidgetInfo>,
}

impl WidgetRegistry {
    pub fn new() -> Self {
        Self {
            widgets: Vec::new(),
        }
    }

    /// Register a widget.
    pub fn register(&mut self, info: WidgetInfo) {
        self.widgets.push(info);
    }

    /// Find a widget by ID.
    pub fn find(&self, id: WidgetId) -> Option<&WidgetInfo> {
        self.widgets.iter().find(|w| w.id == id)
    }

    /// Get all widgets.
    pub fn all(&self) -> &[WidgetInfo] {
        &self.widgets
    }

    /// Clear the registry (call at start of each render).
    pub fn clear(&mut self) {
        self.widgets.clear();
    }

    /// Export to JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.widgets).unwrap_or_else(|_| "[]".to_string())
    }
}
