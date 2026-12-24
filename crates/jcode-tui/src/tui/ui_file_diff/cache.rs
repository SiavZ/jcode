// Purpose: Merge the file on disk with the lines of an edit and cache the rows.
// Invariants: Rebuild an entry when the file size or change time differs. Keep eight entries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_file_diff/cache.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// └── external: tempfile [test]
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui::ui) struct FileContentSignature {
    len_bytes: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::tui::ui) struct FileDiffCacheKey {
    pub(in crate::tui::ui) file_path: String,
    pub(in crate::tui::ui) msg_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui::ui) enum FileDiffDisplayRowKind {
    Normal,
    Add,
    Del,
    Placeholder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui::ui) struct FileDiffDisplayRow {
    pub(in crate::tui::ui) prefix: String,
    pub(in crate::tui::ui) text: String,
    pub(in crate::tui::ui) kind: FileDiffDisplayRowKind,
}

pub(in crate::tui::ui) struct FileDiffViewCacheEntry {
    pub(in crate::tui::ui) file_sig: Option<FileContentSignature>,
    pub(in crate::tui::ui) rows: Vec<FileDiffDisplayRow>,
    pub(in crate::tui::ui) rendered_rows: Vec<Option<Line<'static>>>,
    pub(in crate::tui::ui) first_change_line: usize,
    pub(in crate::tui::ui) additions: usize,
    pub(in crate::tui::ui) deletions: usize,
    pub(in crate::tui::ui) file_ext: Option<String>,
}

#[derive(Default)]
pub(in crate::tui::ui) struct FileDiffViewCacheState {
    pub(in crate::tui::ui) entries: HashMap<FileDiffCacheKey, FileDiffViewCacheEntry>,
    pub(in crate::tui::ui) order: VecDeque<FileDiffCacheKey>,
}

impl FileDiffViewCacheState {
    pub(in crate::tui::ui) fn insert(
        &mut self,
        key: FileDiffCacheKey,
        entry: FileDiffViewCacheEntry,
    ) {
        if !self.entries.contains_key(&key) {
            self.order.push_back(key.clone());
        }
        self.entries.insert(key, entry);

        while self.order.len() > FILE_DIFF_CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

const FILE_DIFF_CACHE_LIMIT: usize = 8;

static FILE_DIFF_CACHE: OnceLock<Mutex<FileDiffViewCacheState>> = OnceLock::new();

pub(in crate::tui::ui) fn file_diff_cache() -> &'static Mutex<FileDiffViewCacheState> {
    FILE_DIFF_CACHE.get_or_init(|| Mutex::new(FileDiffViewCacheState::default()))
}

pub(in crate::tui::ui) fn file_content_signature(file_path: &str) -> Option<FileContentSignature> {
    let metadata = std::fs::metadata(file_path).ok()?;
    Some(FileContentSignature {
        len_bytes: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn diff_lines_for_message(msg: Option<&DisplayMessage>) -> Vec<ParsedDiffLine> {
    let Some(msg) = msg else {
        return Vec::new();
    };
    let Some(tc) = msg.tool_data.as_ref() else {
        return Vec::new();
    };

    let from_content = collect_diff_lines(&msg.content);
    if !from_content.is_empty() {
        from_content
    } else {
        generate_diff_lines_from_tool_input(tc)
    }
}

pub(super) fn build_file_diff_cache_entry(
    file_path: &str,
    msg: Option<&DisplayMessage>,
    file_sig: Option<FileContentSignature>,
) -> FileDiffViewCacheEntry {
    let mut diff_lines = diff_lines_for_message(msg);
    // A patch can change several files and this pane shows one. Keep every line
    // if the patch spells the path another way.
    let is_this_file = |line: &ParsedDiffLine| line.file_path.as_deref() == Some(file_path);
    if diff_lines.iter().any(is_this_file) {
        diff_lines.retain(|line| line.file_path.is_none() || is_this_file(line));
    }
    let file_content = std::fs::read_to_string(file_path).unwrap_or_default();
    let file_ext = std::path::Path::new(file_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_owned);

    struct DiffHunk {
        dels: Vec<String>,
        adds: Vec<String>,
    }

    let mut hunks: Vec<DiffHunk> = Vec::new();
    {
        let mut current_dels: Vec<String> = Vec::new();
        let mut current_adds: Vec<String> = Vec::new();
        for dl in &diff_lines {
            match dl.kind {
                DiffLineKind::Del => {
                    if !current_adds.is_empty() {
                        hunks.push(DiffHunk {
                            dels: current_dels,
                            adds: current_adds,
                        });
                        current_dels = Vec::new();
                        current_adds = Vec::new();
                    }
                    current_dels.push(dl.content.clone());
                }
                DiffLineKind::Add => {
                    current_adds.push(dl.content.clone());
                }
            }
        }
        if !current_dels.is_empty() || !current_adds.is_empty() {
            hunks.push(DiffHunk {
                dels: current_dels,
                adds: current_adds,
            });
        }
    }

    let mut add_to_dels: HashMap<usize, Vec<String>> = HashMap::new();
    let mut orphan_dels: Vec<String> = Vec::new();
    let file_lines_vec: Vec<&str> = file_content.lines().collect();
    let mut used_file_lines: std::collections::HashSet<usize> = std::collections::HashSet::new();

    let mut line_index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, line) in file_lines_vec.iter().enumerate() {
        line_index.entry(line.trim()).or_default().push(index);
    }
    let mut next_line = 0;

    for hunk in &hunks {
        let mut dels = Some(&hunk.dels);
        let mut adds = hunk.adds.as_slice();
        while let Some(first) = adds.first() {
            // The longest match wins. On a tie, the first one after the previous match.
            let starts = line_index
                .get(first.trim())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let (before, after) = starts.split_at(starts.partition_point(|&at| at < next_line));
            let (mut start, mut len) = (0, 0);
            for &candidate in after.iter().chain(before) {
                let run = adds
                    .iter()
                    .zip(&file_lines_vec[candidate..])
                    .zip(candidate..)
                    .take_while(|((add, line), at)| {
                        add.trim() == line.trim() && !used_file_lines.contains(at)
                    })
                    .count();
                if run > len {
                    (start, len) = (candidate, run);
                }
                if len == adds.len() {
                    break;
                }
            }
            // Blank lines alone do not identify a place.
            if adds[..len].iter().any(|add| !add.trim().is_empty()) {
                used_file_lines.extend(start..start + len);
                if let Some(dels) = dels.take() {
                    add_to_dels.insert(start, dels.clone());
                }
                next_line = start + len;
            }
            adds = &adds[len.max(1)..];
        }
        if let Some(dels) = dels {
            orphan_dels.extend(dels.iter().cloned());
        }
    }

    let mut rows: Vec<FileDiffDisplayRow> = Vec::new();
    let mut first_change_line = usize::MAX;
    let mut del_count = 0usize;
    let mut add_count = 0usize;

    let line_num_width = file_lines_vec.len().to_string().len().max(3);
    let gutter_pad = " ".repeat(line_num_width);

    for (i, line_text) in file_lines_vec.iter().enumerate() {
        let line_num = i + 1;

        if let Some(dels) = add_to_dels.get(&i) {
            for del_text in dels {
                if first_change_line == usize::MAX {
                    first_change_line = rows.len();
                }
                del_count += 1;
                rows.push(FileDiffDisplayRow {
                    prefix: format!("{} │-", gutter_pad),
                    text: del_text.clone(),
                    kind: FileDiffDisplayRowKind::Del,
                });
            }
        }

        if used_file_lines.contains(&i) {
            if first_change_line == usize::MAX {
                first_change_line = rows.len();
            }
            add_count += 1;
            rows.push(FileDiffDisplayRow {
                prefix: format!("{:>width$} │+", line_num, width = line_num_width),
                text: (*line_text).to_string(),
                kind: FileDiffDisplayRowKind::Add,
            });
        } else {
            rows.push(FileDiffDisplayRow {
                prefix: format!("{:>width$} │ ", line_num, width = line_num_width),
                text: (*line_text).to_string(),
                kind: FileDiffDisplayRowKind::Normal,
            });
        }
    }

    for del_text in &orphan_dels {
        if first_change_line == usize::MAX {
            first_change_line = rows.len();
        }
        del_count += 1;
        rows.push(FileDiffDisplayRow {
            prefix: format!("{} │-", gutter_pad),
            text: del_text.clone(),
            kind: FileDiffDisplayRowKind::Del,
        });
    }

    if rows.is_empty() {
        rows.push(FileDiffDisplayRow {
            prefix: String::new(),
            text: "File not found or empty".to_string(),
            kind: FileDiffDisplayRowKind::Placeholder,
        });
    }

    let rendered_rows = vec![None; rows.len()];

    FileDiffViewCacheEntry {
        file_sig,
        rows,
        rendered_rows,
        first_change_line,
        additions: add_count,
        deletions: del_count,
        file_ext,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changed rows of the pane as `gutter text`, for a file holding `file` after `patch`.
    fn changed_rows(file: &str, patch: impl Fn(&str) -> String) -> Vec<String> {
        let temp = tempfile::NamedTempFile::new().expect("temp file");
        std::fs::write(temp.path(), file).expect("write file");
        let path = temp.path().to_string_lossy();
        let message = DisplayMessage::tool(patch(&path), crate::message::ToolCall::default());
        build_file_diff_cache_entry(&path, Some(&message), None)
            .rows
            .iter()
            .filter(|row| row.kind != FileDiffDisplayRowKind::Normal)
            .map(|row| format!("{} {}", row.prefix.trim(), row.text))
            .collect()
    }

    #[test]
    fn pane_ignores_changes_to_other_files_of_the_patch() {
        let rows = changed_rows("shared\nnew\n", |path| {
            format!(
                "*** Begin Patch\n*** Update File: other.txt\n@@\n-gone\n+shared\n*** Update File: {path}\n@@\n-old\n+new\n*** End Patch\n"
            )
        });
        assert_eq!(rows, ["│- old", "2 │+ new"]);
    }

    #[test]
    fn added_lines_are_marked_where_the_whole_run_matches() {
        // The first added line also occurs earlier, and context splits the run.
        let rows = changed_rows("{\nx\n}\n{\ny\n}\nlast\n", |path| {
            format!(
                "*** Begin Patch\n*** Update File: {path}\n@@\n-gone\n+{{\n+y\n }}\n+last\n*** End Patch\n"
            )
        });
        assert_eq!(rows, ["│- gone", "4 │+ {", "5 │+ y", "7 │+ last"]);
    }
}
