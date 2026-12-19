// Purpose: Read the bounded tail of task output and remove terminal control text.
// Invariants: Require a regular file, reject symlinks, avoid blocking Unix opens and keep only the latest carriage-return segment.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// └── external: libc [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// └── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
pub(crate) fn open_task_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A replaced artifact must not block the UI or follow another file.
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(std::io::ErrorKind::InvalidData.into())
    }
}

/// The last `max` non-blank lines of a task's output file, with terminal
/// escapes removed. Reads only the end of the file; `None` if it is absent.
pub fn read_output_tail(path: &std::path::Path, max: usize) -> Option<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL_BYTES: u64 = 16 * 1024;
    if max == 0 {
        return Some(Vec::new());
    }
    let mut file = match open_task_file(path) {
        Ok(file) => file,
        Err(error) => {
            crate::logging::debug(&format!(
                "Task output unavailable at {}: {error}",
                path.display()
            ));
            return None;
        }
    };
    let len = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            crate::logging::debug(&format!("Task output metadata unavailable: {error}"));
            return None;
        }
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES))) {
        crate::logging::debug(&format!("Task output seek failed: {error}"));
        return None;
    }
    if let Err(error) = file.take(TAIL_BYTES).read_to_end(&mut bytes) {
        crate::logging::debug(&format!("Task output read failed: {error}"));
        return None;
    }
    let text = crate::message::strip_ansi_escape_sequences(&String::from_utf8_lossy(&bytes));
    let lines: Vec<_> = text
        .lines()
        .map(output_line)
        .filter(|line| !line.trim().is_empty())
        .collect();
    Some(lines[lines.len().saturating_sub(max)..].to_vec())
}

pub(crate) fn single_line(text: &str) -> String {
    let clean = crate::message::strip_ansi_escape_sequences(text);
    clean
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

pub(super) fn output_line(text: &str) -> String {
    let clean = crate::message::strip_ansi_escape_sequences(text);
    clean
        .rsplit('\r')
        .next()
        .unwrap_or(&clean)
        .replace('\t', "    ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}
