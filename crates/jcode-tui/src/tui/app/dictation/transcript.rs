// Purpose: Extract the spoken transcript from dictation command output by stripping ANSI codes, status lines and bracketed prefixes.
// Invariants: Translation lines replace the preceding line, pinyin and status lines are dropped, and empty output yields None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/dictation/transcript.rs
// └── none
pub(super) fn transcript_from_command_output(stdout: &str) -> Option<String> {
    let cleaned = strip_ansi(stdout).replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_status_only_line(line) {
            continue;
        }

        if let Some(translation) = line.strip_prefix('→').map(str::trim) {
            if !translation.is_empty() {
                if !lines.is_empty() {
                    lines.pop();
                }
                lines.push(translation.to_string());
            }
            continue;
        }

        if line.starts_with('拼') {
            continue;
        }

        let content = strip_transcript_prefixes(line);
        if !content.is_empty() {
            lines.push(content.to_string());
        }
    }

    let transcript = lines.join(" ").trim().to_string();
    (!transcript.is_empty()).then_some(transcript)
}

fn strip_transcript_prefixes(line: &str) -> &str {
    let Some(rest) = line.strip_prefix('[') else {
        return line;
    };
    let Some((_, rest)) = rest.split_once(']') else {
        return line;
    };
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix('[')
        && let Some((_, rest)) = rest.split_once(']')
    {
        return rest.trim_start();
    }
    line
}

fn is_status_only_line(line: &str) -> bool {
    line == "=================================================="
        || line.starts_with("Loading WebRTC VAD")
        || line.contains("Live transcription started")
        || line.starts_with('🎤')
        || line.starts_with('📝')
        || line.starts_with("Saving to:")
        || line.starts_with('🌐')
        || line.starts_with("Auto-translating")
        || line.starts_with('🀄')
        || line.starts_with("Pinyin shown")
        || line.starts_with('🎯')
        || line.starts_with("Silence threshold:")
        || line.starts_with("Listening...")
        || line.contains("Recording...")
        || line == "Transcription stopped."
}

fn strip_ansi(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    let mut prev = '\0';
                    for next in chars.by_ref() {
                        if next == '\u{7}' || (prev == '\u{1b}' && next == '\\') {
                            break;
                        }
                        prev = next;
                    }
                }
                _ => {}
            }
            continue;
        }
        result.push(ch);
    }
    result
}
