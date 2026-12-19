// Purpose: Combine built-in vocabulary with optional configured terms and correct recurring transcription errors.
// Invariants: Bound and deduplicate the prompt, reject control characters and discard recognized prompt echoes.
// Outbound module/file tree:
// crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-base/src/config.rs
// └── external: regex [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/tests.rs
// ├── crates/jcode-voice/src/nari/tests/server.rs
// └── crates/jcode-voice/src/nari/transcript.rs
use std::collections::HashSet;

pub(super) const NAME_CONTEXT: &str = "Vocabulary: ";

/// Names Qwen3-ASR otherwise mishears. Keep proper casing: it is copied as-is.
pub(super) const BUILTIN_VOCABULARY: &[&str] = &[
    "Jcode",
    "Jcode Desktop",
    "Handterm",
    "Nari",
    "TypeSafe",
    "GPUI",
    "Wayland",
    "niri",
    "Copilot",
    "swarm",
    "hot reload",
    "Claude",
    "Claude Code",
    "Codex",
    "OpenAI",
    "Anthropic",
    "Gemini",
    "Cursor",
    "Opus",
    "Sonnet",
    "GPT",
    "Qwen",
    "Ollama",
    // Coding agent vocabulary.
    "MCP",
    "LLM",
    "API",
    "SDK",
    "CLI",
    "TUI",
    "subagent",
    "system prompt",
    "context window",
    "tool call",
    "GitHub",
    "PR",
    "repo",
    "Rust",
    "Cargo",
    "TypeScript",
    "JSON",
    "YAML",
    "OAuth",
    "tmux",
    "Neovim",
];
/// Whole-word product-name corrections applied to each transcript revision.
const BUILTIN_CORRECTIONS: &[(&str, &str)] = &[
    (r"j[\s.-]?code", "Jcode"),
    (r"jay[\s-]?code", "Jcode"),
    (r"(?:jade|jake)[\s-]?code", "Jcode"),
    (r"jcode[\s-]?desktop", "Jcode Desktop"),
];

fn corrections() -> &'static [(regex::Regex, &'static str)] {
    static CORRECTIONS: std::sync::OnceLock<Vec<(regex::Regex, &'static str)>> =
        std::sync::OnceLock::new();
    CORRECTIONS.get_or_init(|| {
        BUILTIN_CORRECTIONS
            .iter()
            .filter_map(|(pattern, fixed)| {
                let pattern = format!(r"(?i)\b{pattern}\b");
                match regex::Regex::new(&pattern) {
                    Ok(regex) => Some((regex, *fixed)),
                    Err(error) => {
                        eprintln!("Voice correction rule could not compile: {error}");
                        None
                    }
                }
            })
            .collect()
    })
}

/// Correct product names and discard recognition prompt echoes on silence.
pub fn correct_transcript(text: &str) -> String {
    let text = corrections()
        .iter()
        .fold(text.to_owned(), |text, (pattern, fixed)| {
            pattern.replace_all(&text, *fixed).into_owned()
        });
    if is_prompt_echo(&text) {
        String::new()
    } else {
        text
    }
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Minimum consecutive prompt words used to detect an echo.
const ECHO_NGRAM: usize = 5;

fn prompt_ngrams() -> &'static HashSet<Vec<String>> {
    static NGRAMS: std::sync::OnceLock<HashSet<Vec<String>>> = std::sync::OnceLock::new();
    NGRAMS.get_or_init(|| {
        // Compare in corrected form, since transcripts are corrected first.
        let prompt = corrections()
            .iter()
            .fold(build_prompt(&[]), |text, (pattern, fixed)| {
                pattern.replace_all(&text, *fixed).into_owned()
            });
        words(&prompt)
            .windows(ECHO_NGRAM)
            .map(<[String]>::to_vec)
            .collect()
    })
}

/// True when most of the transcript is copied from the recognition prompt.
fn is_prompt_echo(text: &str) -> bool {
    let words = words(text);
    if words.len() < ECHO_NGRAM {
        return false;
    }
    let ngrams = prompt_ngrams();
    let mut covered = vec![false; words.len()];
    for (start, window) in words.windows(ECHO_NGRAM).enumerate() {
        if ngrams.contains(window) {
            covered[start..start + ECHO_NGRAM].fill(true);
        }
    }
    let covered = covered.iter().filter(|c| **c).count();
    covered * 5 >= words.len() * 3
}

/// Conservative bound on the recognition context sent per session.
pub(super) const MAX_PROMPT_CHARS: usize = 1000;

/// Recognition context: built-in names plus desktop `[dictation] vocabulary`,
/// deduplicated case-insensitively and bounded without splitting a term.
pub fn recognition_prompt() -> String {
    #[cfg(feature = "desktop-config")]
    {
        build_prompt(&jcode_base::config::config().dictation.vocabulary)
    }
    #[cfg(not(feature = "desktop-config"))]
    {
        build_prompt(&[])
    }
}

pub(super) fn build_prompt(extra: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut prompt = String::new();
    let terms = BUILTIN_VOCABULARY
        .iter()
        .copied()
        .chain(extra.iter().map(String::as_str));
    for term in terms {
        if term.chars().any(char::is_control) {
            continue;
        }
        let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
        let term = term.trim_matches(',').trim();
        if term.is_empty() {
            continue;
        }
        if !seen.insert(term.to_lowercase()) {
            continue;
        }
        let sep = if prompt.is_empty() { "" } else { ", " };
        let used = NAME_CONTEXT.chars().count() + prompt.chars().count() + 1;
        if used + sep.len() + term.chars().count() > MAX_PROMPT_CHARS {
            break;
        }
        prompt.push_str(sep);
        prompt.push_str(term);
    }
    format!("{NAME_CONTEXT}{prompt}.")
}
