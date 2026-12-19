// Purpose: Serialize test evidence, timestamped log bundles and scripted interaction steps.
// Invariants: Keep event order, sanitize generated filenames and propagate file and decode failures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/test_harness/bundle.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/test_harness.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/test_harness/bundle.rs
// └── crates/jcode-tui/src/tui/test_harness.rs
use super::*;

// ============================================================================
// Test Log Bundle
// ============================================================================

/// A comprehensive test log bundle for debugging and CI.
#[derive(Debug, Serialize, Deserialize)]
pub struct TestBundle {
    /// Test name/description
    pub name: String,
    /// Start timestamp
    pub started_at: String,
    /// End timestamp (if complete)
    pub ended_at: Option<String>,
    /// Test duration in ms
    pub duration_ms: Option<u64>,
    /// Overall pass/fail status
    pub passed: Option<bool>,
    /// Recorded events
    pub events: Vec<RecordedEvent>,
    /// Captured frames (normalized)
    pub frames: Vec<serde_json::Value>,
    /// Debug trace events
    pub trace: Vec<serde_json::Value>,
    /// Assertion results
    pub assertions: Vec<serde_json::Value>,
    /// Stdout captured
    pub stdout: Vec<String>,
    /// Stderr captured
    pub stderr: Vec<String>,
    /// App logs captured
    pub app_logs: Vec<String>,
    /// Error messages
    pub errors: Vec<String>,
    /// Arbitrary metadata
    pub metadata: serde_json::Map<String, serde_json::Value>,
}

impl TestBundle {
    /// Create a new test bundle.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            started_at: chrono_now(),
            ended_at: None,
            duration_ms: None,
            passed: None,
            events: Vec::new(),
            frames: Vec::new(),
            trace: Vec::new(),
            assertions: Vec::new(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            app_logs: Vec::new(),
            errors: Vec::new(),
            metadata: serde_json::Map::new(),
        }
    }

    /// Mark the test as complete.
    pub fn complete(&mut self, passed: bool) {
        self.ended_at = Some(chrono_now());
        self.passed = Some(passed);
        // Duration would be calculated from timestamps
    }

    /// Add an event.
    pub fn add_event(&mut self, event: RecordedEvent) {
        self.events.push(event);
    }

    /// Add a frame capture.
    pub fn add_frame(&mut self, frame: serde_json::Value) {
        self.frames.push(frame);
    }

    /// Add a trace event.
    pub fn add_trace(&mut self, trace: serde_json::Value) {
        self.trace.push(trace);
    }

    /// Add an assertion result.
    pub fn add_assertion(&mut self, assertion: serde_json::Value) {
        self.assertions.push(assertion);
    }

    /// Add stdout line.
    pub fn add_stdout(&mut self, line: &str) {
        self.stdout.push(line.to_string());
    }

    /// Add stderr line.
    pub fn add_stderr(&mut self, line: &str) {
        self.stderr.push(line.to_string());
    }

    /// Add app log line.
    pub fn add_log(&mut self, line: &str) {
        self.app_logs.push(line.to_string());
    }

    /// Add error.
    pub fn add_error(&mut self, error: &str) {
        self.errors.push(error.to_string());
    }

    /// Set metadata value.
    pub fn set_metadata(&mut self, key: &str, value: serde_json::Value) {
        self.metadata.insert(key.to_string(), value);
    }

    /// Export to JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Save to file.
    pub fn save(&self, path: &PathBuf) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create(path)?;
        file.write_all(self.to_json().as_bytes())?;
        Ok(())
    }

    /// Load from file.
    pub fn load(path: &PathBuf) -> std::io::Result<Self> {
        let content = fs::read_to_string(path)?;
        serde_json::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Get default bundle output path.
    pub fn default_path(name: &str) -> PathBuf {
        jcode_env::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("jcode")
            .join("test-bundles")
            .join(format!("{}.json", sanitize_filename(name)))
    }
}

fn chrono_now() -> String {
    // Simple ISO 8601 timestamp
    let now = std::time::SystemTime::now();
    let duration = now
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}ms", duration.as_millis())
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

// ============================================================================
// Test Script DSL
// ============================================================================

/// A test script for automated testing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestScript {
    /// Script name
    pub name: String,
    /// Description
    pub description: Option<String>,
    /// Steps to execute
    pub steps: Vec<TestStep>,
    /// Setup commands (run before steps)
    pub setup: Vec<String>,
    /// Teardown commands (run after steps)
    pub teardown: Vec<String>,
}

/// A single step in a test script.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum TestStep {
    /// Send a message
    Message { content: String },
    /// Inject key presses
    Keys { keys: String },
    /// Set input text directly
    SetInput { text: String },
    /// Submit current input
    Submit,
    /// Wait for processing to complete
    WaitIdle { timeout_ms: Option<u64> },
    /// Wait fixed time
    Wait { ms: u64 },
    /// Run assertions
    Assert { assertions: Vec<serde_json::Value> },
    /// Take a snapshot
    Snapshot { name: String },
    /// Add checkpoint marker
    Checkpoint { name: String },
    /// Run arbitrary debug command
    Command { cmd: String },
    /// Scroll the view
    Scroll { direction: String },
}

impl TestScript {
    /// Create a new empty script.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            description: None,
            steps: Vec::new(),
            setup: Vec::new(),
            teardown: Vec::new(),
        }
    }

    /// Add a step.
    pub fn step(mut self, step: TestStep) -> Self {
        self.steps.push(step);
        self
    }

    /// Export to JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Load from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}
