// Purpose: Decode short commit logs, numstat records and porcelain status pairs for the changes widget.
// Invariants: Treat binary counts as unknown, distinguish ahead commits and preserve conflict precedence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/git_output.rs
// ├── crates/jcode-base/src/logging.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/git_output.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// └── crates/jcode-tui/src/tui/cloud_git.rs
/// Parse `git log --shortstat --format=%x1e%h%x1f%ct%x1f%s`. The first
/// `ahead` commits are the ones not yet on the upstream.
pub(crate) fn parse_recent_commits(
    text: &str,
    ahead: usize,
) -> Vec<crate::tui::info_widget::RecentCommit> {
    text.split('\x1e')
        .filter(|record| !record.trim().is_empty())
        .enumerate()
        .filter_map(|(index, record)| {
            let mut lines = record.lines();
            let mut fields = lines.next()?.splitn(3, '\x1f');
            let hash = fields.next()?.trim().to_string();
            let timestamp = match fields.next()?.trim().parse() {
                Ok(timestamp) => timestamp,
                Err(error) => {
                    crate::logging::debug(&format!("Cannot parse git commit timestamp: {error}"));
                    return None;
                }
            };
            let subject = fields.next().unwrap_or("").trim().to_string();
            let (mut added, mut removed) = (None, None);
            // " 3 files changed, 12 insertions(+), 4 deletions(-)"
            for part in lines.flat_map(|l| l.split(',')) {
                let part = part.trim();
                let n = part.split_whitespace().next().and_then(|n| n.parse().ok());
                if part.contains("insertion") {
                    added = n;
                } else if part.contains("deletion") {
                    removed = n;
                } else if part.contains("changed") {
                    added = added.or(Some(0));
                    removed = removed.or(Some(0));
                }
            }
            Some(crate::tui::info_widget::RecentCommit {
                hash,
                subject,
                timestamp,
                unpushed: index < ahead,
                added,
                removed,
            })
        })
        .collect()
}

/// Parse `git diff --numstat` into path -> (added, removed). Binary files
/// report `-` and map to `None` counts.
pub(crate) fn parse_numstat(
    text: &str,
) -> std::collections::HashMap<String, (Option<usize>, Option<usize>)> {
    let mut out = std::collections::HashMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // Renames: `old => new` or `dir/{old => new}/file`.
        let path = if let (Some(open), Some(close)) = (path.find('{'), path.find('}')) {
            let inner = &path[open + 1..close];
            let new = inner.rsplit(" => ").next().unwrap_or(inner);
            format!("{}{}{}", &path[..open], new, &path[close + 1..]).replace("//", "/")
        } else {
            path.rsplit(" => ").next().unwrap_or(path).to_string()
        };
        out.insert(path, (a.parse().ok(), r.parse().ok()));
    }
    out
}

/// Collapse a porcelain `XY` pair into the single letter the Changes widget
/// shows. Conflicts win, then the worktree side (what the user is editing),
/// then the index side.
pub(crate) fn porcelain_status_letter(index: u8, worktree: u8) -> char {
    if index == b'?' {
        return '?';
    }
    if index == b'U' || worktree == b'U' || (index == b'A' && worktree == b'A') {
        return 'U';
    }
    let pick = if worktree != b' ' { worktree } else { index };
    match pick {
        b'M' | b'T' => 'M',
        b'A' => 'A',
        b'D' => 'D',
        b'R' | b'C' => 'R',
        _ => 'M',
    }
}
