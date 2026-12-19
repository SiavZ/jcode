// Purpose: Copy eligible Codex skill folders into an absent Jcode skill store and report copy outcomes.
// Invariants: Skip existing destinations and retain symlink handling without copying live Claude skill directories.
// Outbound module/file tree:
// crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/storage.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/skill/import.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/loading.rs
// └── crates/jcode-base/src/skill_tests.rs
use super::*;

/// Outcome of importing one external skills directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct SkillCopyStats {
    pub(super) copied: usize,
    pub(super) skipped: usize,
    pub(super) failed: usize,
}

impl SkillRegistry {
    /// Import skills from Codex CLI on first run.
    /// Only runs if ~/.jcode/skills/ doesn't exist yet. Claude Code skills are
    /// not copied: `~/.claude/skills` is read live by [`Self::global_skill_dirs`].
    pub(super) fn import_from_external() {
        let jcode_skills = match crate::storage::jcode_dir() {
            Ok(dir) => dir.join("skills"),
            Err(_) => return,
        };

        if jcode_skills.exists() {
            return; // Not first run
        }

        let mut sources = Vec::new();
        let mut copied = Vec::new();

        // Import from Codex CLI (~/.codex/skills/)
        if let Ok(codex_skills) = crate::storage::user_home_path(".codex/skills")
            && codex_skills.is_dir()
        {
            let count = Self::copy_skills_dir(&codex_skills, &jcode_skills).copied;
            if count > 0 {
                sources.push(format!("{} from Codex CLI", count));
                copied.extend(Self::list_skill_names(&jcode_skills));
            }
        }

        if !sources.is_empty() {
            // Deduplicate names
            copied.sort();
            copied.dedup();
            crate::logging::info(&format!(
                "Skills: Imported {} ({}) from {}",
                copied.len(),
                copied.join(", "),
                sources.join(" + "),
            ));
        }
    }

    /// Copy skill directories from src to dst.
    pub(super) fn copy_skills_dir(src: &Path, dst: &Path) -> SkillCopyStats {
        let mut stats = SkillCopyStats::default();
        let entries = match std::fs::read_dir(src) {
            Ok(e) => e,
            Err(_) => return stats,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };

            // Skip Codex system skills
            if name.starts_with('.') {
                continue;
            }

            // Only copy if SKILL.md exists
            if !path.join("SKILL.md").exists() {
                continue;
            }

            let dest = dst.join(&name);
            // An earlier source (e.g. ~/.claude/skills) may already have imported
            // this skill, often because ~/.codex/skills links to the same
            // directory. Copying over it fails on read-only files such as
            // `.git/objects/**` (issue #1404), and the first copy wins anyway.
            if dest.exists() {
                stats.skipped += 1;
                continue;
            }
            if let Err(e) = Self::copy_dir_recursive(&path, &dest) {
                crate::logging::error(&format!("Failed to copy skill '{}': {}", name, e));
                stats.failed += 1;
                continue;
            }
            stats.copied += 1;
        }
        stats
    }

    /// Recursively copy a directory
    fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let src_path = entry.path();
            let dst_path = dst.join(entry.file_name());

            if src_path.is_dir() {
                Self::copy_dir_recursive(&src_path, &dst_path)?;
            } else if src_path.is_symlink() {
                // Resolve symlink and copy the target
                let target = std::fs::read_link(&src_path)?;
                // Try to create symlink, fall back to copying the file
                if crate::platform::symlink_or_copy(&target, &dst_path).is_err()
                    && let Ok(resolved) = std::fs::canonicalize(&src_path)
                {
                    std::fs::copy(&resolved, &dst_path)?;
                }
            } else {
                std::fs::copy(&src_path, &dst_path)?;
            }
        }
        Ok(())
    }

    /// List skill directory names
    fn list_skill_names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .ok()
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().to_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }
}
