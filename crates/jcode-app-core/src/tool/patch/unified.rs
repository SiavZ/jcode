// Purpose: Decode file headers and render exact hunks against the original line coordinates.
// Invariants: Validate counts, offsets, overlap and newline markers before splicing in reverse order.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/patch/unified.rs
// └── external: anyhow [runtime]
use anyhow::Result;

#[derive(Debug)]
pub(super) struct FilePatch {
    pub(super) path: String,
    pub(super) hunks: Vec<Hunk>,
    pub(super) is_new: bool,
    pub(super) is_delete: bool,
}

#[derive(Debug)]
pub(super) struct Hunk {
    pub(super) old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
    old_lines: Vec<String>,
    new_lines: Vec<String>,
    old_no_newline: bool,
    new_no_newline: bool,
}

pub(super) fn parse_patch(text: &str) -> Result<Vec<FilePatch>> {
    let mut patches = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        // Look for --- line
        if lines[i].starts_with("---") {
            let old_file = lines[i]
                .strip_prefix("--- ")
                .unwrap_or("")
                .split('\t')
                .next()
                .unwrap_or("");

            i += 1;
            anyhow::ensure!(
                i < lines.len() && lines[i].starts_with("+++ "),
                "missing +++ file header"
            );

            let new_file = lines[i]
                .strip_prefix("+++ ")
                .unwrap_or("")
                .split('\t')
                .next()
                .unwrap_or("");

            // Determine the actual file path
            let path = if new_file == "/dev/null" {
                old_file.strip_prefix("a/").unwrap_or(old_file).to_string()
            } else {
                new_file.strip_prefix("b/").unwrap_or(new_file).to_string()
            };

            let is_new = old_file == "/dev/null";
            let is_delete = new_file == "/dev/null";
            anyhow::ensure!(
                !old_file.is_empty() && !new_file.is_empty() && !(is_new && is_delete),
                "invalid unified file headers"
            );
            anyhow::ensure!(
                is_new
                    || is_delete
                    || old_file.strip_prefix("a/").unwrap_or(old_file)
                        == new_file.strip_prefix("b/").unwrap_or(new_file),
                "unified rename headers are not supported; no files changed"
            );

            i += 1;

            // Parse hunks
            let mut hunks = Vec::new();
            while i < lines.len() && !lines[i].starts_with("---") {
                if lines[i].starts_with("@@") {
                    hunks.push(parse_hunk(&lines, &mut i)?);
                } else {
                    anyhow::ensure!(
                        !lines[i].starts_with(['+', '-', ' ']),
                        "unexpected line outside hunk: {}",
                        lines[i]
                    );
                    i += 1;
                }
            }

            if !hunks.is_empty() || is_new || is_delete {
                patches.push(FilePatch {
                    path,
                    hunks,
                    is_new,
                    is_delete,
                });
            }
        } else {
            i += 1;
        }
    }

    Ok(patches)
}

fn parse_hunk(lines: &[&str], i: &mut usize) -> Result<Hunk> {
    let header = lines[*i];
    let parts: Vec<&str> = header.split_whitespace().collect();
    anyhow::ensure!(
        parts.len() >= 4 && parts[0] == "@@" && parts[3] == "@@",
        "invalid hunk header: {header}"
    );
    let range = |text: &str, prefix: char| -> Result<(usize, usize)> {
        let text = text
            .strip_prefix(prefix)
            .ok_or_else(|| anyhow::anyhow!("invalid hunk range: {header}"))?;
        let mut numbers = text.split(',');
        let start: usize = numbers.next().unwrap_or("").parse()?;
        let count: usize = numbers.next().unwrap_or("1").parse()?;
        anyhow::ensure!(
            numbers.next().is_none() && (start > 0 || count == 0),
            "invalid hunk range: {header}"
        );
        Ok((start, count))
    };
    let (old_start, old_count) = range(parts[1], '-')?;
    let (new_start, new_count) = range(parts[2], '+')?;
    let mut hunk = Hunk {
        old_start,
        old_count,
        new_start,
        new_count,
        old_lines: Vec::new(),
        new_lines: Vec::new(),
        old_no_newline: false,
        new_no_newline: false,
    };
    *i += 1;
    let mut previous = None;
    while *i < lines.len() {
        let line = lines[*i];
        if line == "\\ No newline at end of file" {
            match previous {
                Some('-') => hunk.old_no_newline = true,
                Some('+') => hunk.new_no_newline = true,
                Some(' ') => {
                    hunk.old_no_newline = true;
                    hunk.new_no_newline = true;
                }
                _ => anyhow::bail!("newline marker without a preceding hunk line"),
            }
            *i += 1;
            previous = None;
            continue;
        }
        if hunk.old_lines.len() == old_count && hunk.new_lines.len() == new_count {
            break;
        }
        let prefix = line
            .chars()
            .next()
            .ok_or_else(|| anyhow::anyhow!("unprefixed empty hunk line: {header}"))?;
        match prefix {
            '-' => hunk.old_lines.push(line[1..].to_owned()),
            '+' => hunk.new_lines.push(line[1..].to_owned()),
            ' ' => {
                hunk.old_lines.push(line[1..].to_owned());
                hunk.new_lines.push(line[1..].to_owned());
            }
            _ => anyhow::bail!("incomplete or invalid hunk: {header}"),
        }
        anyhow::ensure!(
            hunk.old_lines.len() <= old_count && hunk.new_lines.len() <= new_count,
            "hunk line count exceeds header: {header}"
        );
        previous = Some(prefix);
        *i += 1;
    }
    anyhow::ensure!(
        hunk.old_lines.len() == old_count && hunk.new_lines.len() == new_count,
        "hunk line count does not match header: {header}"
    );
    Ok(hunk)
}

/// Strict coordinates, not fuzzy matching: an offset accepted by git apply
/// is not permission to splice some other text in the fallback applier.
pub(super) fn render_patch(patch: &FilePatch, old: &str) -> Result<String> {
    let mut lines: Vec<String> = old.split_terminator('\n').map(str::to_owned).collect();
    // The parser's str::lines() removes CRLF terminators. Compare logical
    // lines too, but keep the original bytes outside the replaced hunks.
    let crlf = old
        .split_once('\n')
        .is_some_and(|(line, _)| line.ends_with('\r'));
    let mut previous_end = 0;
    let mut delta: i128 = 0;
    let mut trailing_newline = old.ends_with('\n');
    for hunk in &patch.hunks {
        let start = if hunk.old_count == 0 {
            hunk.old_start
        } else {
            hunk.old_start - 1
        };
        let end = start
            .checked_add(hunk.old_count)
            .ok_or_else(|| anyhow::anyhow!("hunk range overflow"))?;
        anyhow::ensure!(
            start >= previous_end && end <= lines.len(),
            "{}: hunk at old line {} is out of bounds or overlaps; no files changed",
            patch.path,
            hunk.old_start
        );
        anyhow::ensure!(
            !hunk.old_lines.is_empty() || old.is_empty(),
            "{}: context-free insertion cannot be verified; regenerate patch with context",
            patch.path
        );
        anyhow::ensure!(
            lines[start..end].iter().enumerate().all(|(offset, line)| {
                let terminated = start + offset + 1 < lines.len() || old.ends_with('\n');
                let logical = if terminated {
                    line.strip_suffix('\r').unwrap_or(line)
                } else {
                    line
                };
                logical == hunk.old_lines[offset]
            }),
            "{}: context mismatch at old line {}; stale coordinates, regenerate patch against current contents; no files changed",
            patch.path,
            hunk.old_start
        );
        let new_index = if hunk.new_count == 0 {
            hunk.new_start
        } else {
            hunk.new_start - 1
        };
        anyhow::ensure!(
            new_index as i128 == start as i128 + delta,
            "{}: inconsistent new hunk coordinates",
            patch.path
        );
        if end == lines.len() && hunk.old_count > 0 {
            anyhow::ensure!(
                hunk.old_no_newline != old.ends_with('\n'),
                "{}: old EOF newline does not match contents",
                patch.path
            );
        }
        if hunk.old_no_newline {
            anyhow::ensure!(
                end == lines.len() && !old.ends_with('\n'),
                "{}: old EOF marker does not match contents",
                patch.path
            );
        }
        if hunk.new_no_newline {
            anyhow::ensure!(
                end == lines.len(),
                "{}: new EOF marker is not at end of file",
                patch.path
            );
        }
        if end == lines.len() {
            trailing_newline = !hunk.new_no_newline;
        }
        previous_end = end;
        delta += hunk.new_count as i128 - hunk.old_count as i128;
    }
    for hunk in patch.hunks.iter().rev() {
        let start = if hunk.old_count == 0 {
            hunk.old_start
        } else {
            hunk.old_start - 1
        };
        lines.splice(
            start..start + hunk.old_count,
            hunk.new_lines.iter().enumerate().map(|(index, line)| {
                let terminated = index + 1 < hunk.new_lines.len() || !hunk.new_no_newline;
                if crlf && terminated {
                    format!("{line}\r")
                } else {
                    line.clone()
                }
            }),
        );
    }
    let mut content = lines.join("\n");
    if trailing_newline && !lines.is_empty() {
        content.push('\n');
    }
    Ok(content)
}
