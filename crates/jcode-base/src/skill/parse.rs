// Purpose: Read skill files, normalize frontmatter and retain per-file load failures for inspection.
// Invariants: Recover loose YAML only where supported, preserve invocation restrictions and continue past malformed sibling skills.
// Outbound module/file tree:
// crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/skill.rs
// ├── external: anyhow [runtime]
// ├── external: serde_yaml [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/skill/parse.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-base/src/skill/plugin_commands.rs
// ├── crates/jcode-base/src/skill/plugins.rs
// ├── crates/jcode-base/src/skill_tests.rs
// ├── crates/jcode-base/src/skill_tests/frontmatter.rs
// └── crates/jcode-base/src/skill_tests/plugins.rs
use super::*;

impl SkillRegistry {
    /// Load skills from a directory
    pub(super) fn load_from_dir(&mut self, dir: &Path) -> Result<()> {
        if !dir.is_dir() {
            return Ok(());
        }

        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_dir() {
                let skill_file = path.join("SKILL.md");
                if skill_file.exists() {
                    self.load_skill_file(&skill_file, None);
                }
            }
        }

        Ok(())
    }

    /// Parse one discovered `SKILL.md` and register it, or record why it was
    /// rejected. Returns whether the skill loaded.
    fn load_skill_file(&mut self, skill_file: &Path, prefix: Option<&str>) -> bool {
        match Self::parse_skill(skill_file) {
            Ok(mut skill) => {
                self.load_errors.retain(|failed| failed.path != skill_file);
                if let Some(prefix) = prefix {
                    skill.name = format!("{prefix}:{}", skill.name);
                    self.plugin_keys.insert(skill.name.clone());
                } else {
                    self.plugin_keys.remove(&skill.name);
                }
                self.command_origins.remove(&skill.name);
                self.insert_loaded_skill(skill);
                true
            }
            Err(error) => {
                self.load_errors.retain(|failed| failed.path != skill_file);
                self.load_errors.push(SkillLoadError {
                    path: skill_file.to_path_buf(),
                    error: format!("{error:#}"),
                });
                false
            }
        }
    }

    /// Parse a SKILL.md file
    pub(super) fn parse_skill(path: &Path) -> Result<Skill> {
        Self::parse_skill_inner(path).map_err(|error| {
            crate::logging::warn(&format!(
                "Failed to parse skill file '{}': {}",
                path.display(),
                error
            ));
            error
        })
    }

    pub(super) fn parse_skill_inner(path: &Path) -> Result<Skill> {
        let content = std::fs::read_to_string(path)?;

        // Parse YAML frontmatter
        let (frontmatter, body) = Self::parse_frontmatter(&content)?;

        let SkillFrontmatter {
            name,
            description,
            allowed_tools,
            disable_model_invocation,
        } = frontmatter;
        let description = description
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| description_from_body(&body));
        let name = match name {
            Some(name) => name,
            None => path
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .ok_or_else(|| anyhow::anyhow!("Skill has no name and no directory name"))?
                .to_string(),
        };

        let allowed_tools = allowed_tools.map(|tools| match tools {
            AllowedTools::CommaDelimited(tools) => tools
                .split(',')
                .map(|tool| tool.trim().to_string())
                .collect(),
            AllowedTools::Sequence(tools) => tools,
        });
        Ok(Skill {
            name,
            description,
            allowed_tools,
            disable_model_invocation,
            content: body,
            path: path.to_path_buf(),
            search_text: std::sync::OnceLock::new(),
        })
    }

    /// Parse YAML frontmatter from markdown
    pub(super) fn parse_frontmatter(content: &str) -> Result<(SkillFrontmatter, String)> {
        let content = content.trim();

        if !content.starts_with("---") {
            anyhow::bail!("Missing YAML frontmatter");
        }

        let rest = &content[3..];
        // The closing fence is a line of its own; a bare `find("---")` would
        // stop at `---` inside a description.
        let end = rest
            .find("\n---")
            .ok_or_else(|| anyhow::anyhow!("Unclosed frontmatter"))?;

        let yaml = &rest[..end];
        let body = rest[end + 4..].trim().to_string();

        let frontmatter: SkillFrontmatter = match serde_yaml::from_str(yaml) {
            Ok(frontmatter) => frontmatter,
            // Claude Code retries with loose values quoted, so a description
            // like `Triggers on: explore ...` still loads instead of vanishing.
            Err(error) => match serde_yaml::from_str(&quote_lossy_values(yaml)) {
                Ok(frontmatter) => frontmatter,
                // Ignore malformed optional metadata, but keep valid YAML with
                // incorrect field types as an error.
                Err(_) if serde_yaml::from_str::<serde_yaml::Value>(yaml).is_err() => {
                    Self::parse_frontmatter_lenient(yaml).ok_or(error)?
                }
                Err(_) => return Err(error.into()),
            },
        };

        Ok((frontmatter, body))
    }

    /// Fallback for frontmatter that is not valid YAML: read the top-level
    /// `name`, `description` and `allowed-tools` keys as plain text and ignore
    /// everything else. Retains optional fields and the invocation restriction used by plugin skills.
    fn parse_frontmatter_lenient(yaml: &str) -> Option<SkillFrontmatter> {
        fn top_level_key(line: &str) -> Option<(&str, &str)> {
            if line.starts_with([' ', '\t', '#', '-']) {
                return None;
            }
            let (key, rest) = line.split_once(':')?;
            let valid = !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            (valid && (rest.is_empty() || rest.starts_with([' ', '\t']))).then_some((key, rest))
        }
        fn unquote(value: &str) -> String {
            let value = value.trim();
            for quote in ['"', '\''] {
                if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
                    return value[1..value.len() - 1].to_string();
                }
            }
            value.to_string()
        }

        let mut entries: Vec<(&str, Vec<&str>)> = Vec::new();
        for line in yaml.lines() {
            if let Some((key, rest)) = top_level_key(line) {
                entries.push((key, vec![rest]));
            } else if let Some((_, lines)) = entries.last_mut() {
                lines.push(line);
            }
        }
        let scalar = |key: &str| -> Option<String> {
            let (_, lines) = entries.iter().find(|(entry, _)| *entry == key)?;
            let first = lines[0].trim();
            // Block scalar indicators (`>-`, `|`) carry no text of their own.
            let head = if first.starts_with(['>', '|']) {
                ""
            } else {
                first
            };
            let joined = std::iter::once(head)
                .chain(lines[1..].iter().map(|line| line.trim()))
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let value = unquote(&joined);
            (!value.is_empty()).then_some(value)
        };

        let name = scalar("name");
        let description = scalar("description");
        let allowed_tools = entries
            .iter()
            .find(|(entry, _)| *entry == "allowed-tools")
            .and_then(|(_, lines)| {
                let inline = lines[0]
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']');
                if !inline.is_empty() {
                    return Some(AllowedTools::CommaDelimited(inline.to_string()));
                }
                let items: Vec<String> = lines[1..]
                    .iter()
                    .filter_map(|line| line.trim().strip_prefix('-'))
                    .map(unquote)
                    .filter(|item| !item.is_empty())
                    .collect();
                (!items.is_empty()).then_some(AllowedTools::Sequence(items))
            });
        let disable_model_invocation = match scalar("disable-model-invocation")
            .map(|value| serde_yaml::from_str(&value))
            .transpose()
        {
            Ok(value) => value.unwrap_or(false),
            Err(error) => {
                crate::logging::debug(&format!("Invalid skill invocation restriction: {error}"));
                return None;
            }
        };
        Some(SkillFrontmatter {
            name,
            description,
            allowed_tools,
            disable_model_invocation,
        })
    }

    /// Load skills from a directory and return count
    pub(super) fn load_from_dir_count(&mut self, dir: &Path) -> Result<usize> {
        self.load_from_dir_prefixed(dir, None)
    }

    /// Load skills from a directory, naming each `<prefix>:<name>` when a
    /// plugin prefix is given, and return the count.
    pub(super) fn load_from_dir_prefixed(
        &mut self,
        dir: &Path,
        prefix: Option<&str>,
    ) -> Result<usize> {
        if !dir.is_dir() {
            return Ok(0);
        }

        let mut count = 0;
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_dir() {
                let skill_file = path.join("SKILL.md");
                if skill_file.exists() && self.load_skill_file(&skill_file, prefix) {
                    count += 1;
                }
            }
        }

        Ok(count)
    }
}

/// Claude Code's description for a skill without one: the body's first
/// non-empty line, minus a Markdown heading marker, cut to 100 characters.
pub(super) fn description_from_body(body: &str) -> String {
    let Some(line) = body.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return "Custom item".to_string();
    };
    let heading = line.trim_start_matches('#');
    let text = if heading.len() < line.len() && heading.starts_with(char::is_whitespace) {
        heading.trim_start()
    } else {
        line
    };
    if text.chars().count() > 100 {
        format!("{}...", text.chars().take(97).collect::<String>())
    } else {
        text.to_string()
    }
}

/// Claude Code's frontmatter fallback: double-quote each top-level
/// `key: value` whose unquoted value holds YAML syntax (`: `, `#`, `[`, ...)
/// and turn leading tabs into spaces, so loosely written SKILL.md files parse.
fn quote_lossy_values(yaml: &str) -> String {
    const SPECIAL: &[char] = &[
        '{', '}', '[', ']', '*', '&', '#', '!', '|', '>', '%', '@', '`',
    ];
    let quote = |line: &str| -> Option<String> {
        let (key, rest) = line.split_once(':')?;
        let key_ok = !key.is_empty()
            && key
                .chars()
                .all(|ch| ch.is_ascii_alphabetic() || matches!(ch, '_' | '-'));
        if !key_ok || !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let value = rest.trim_start();
        let quoted = (value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''));
        let flow_list = value.starts_with('[')
            && value.ends_with(']')
            && serde_yaml::from_str::<Vec<serde_yaml::Value>>(value).is_ok();
        let needs_quotes = value.contains(": ") || value.contains(SPECIAL);
        (!value.is_empty() && !quoted && !flow_list && needs_quotes).then(|| {
            let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
            format!("{key}: \"{escaped}\"")
        })
    };
    yaml.lines()
        .map(|line| {
            let line = quote(line).unwrap_or_else(|| line.to_string());
            let tabs = line.len() - line.trim_start_matches('\t').len();
            format!("{}{}", "  ".repeat(tabs), &line[tabs..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}
