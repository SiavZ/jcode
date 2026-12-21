// Purpose: Deserialize message arrays into counts, token totals, first prompts and bounded search samples.
// Invariants: Respect display roles and fork markers, merge newest timestamps and include inherited searchable text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// └── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
use super::*;

pub(super) const INITIAL_TRANSCRIPT_SEARCH_BUDGET_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct SessionMessageSummaryData {
    pub(super) visible_message_count: usize,
    pub(super) user_message_count: usize,
    pub(super) assistant_message_count: usize,
    /// Observed lower bound only, including partial and response-only records.
    pub(super) estimated_tokens: usize,
    pub(super) first_user_prompt: Option<String>,
    /// A fork boundary overrides the opening intent of earlier snapshot/journal data.
    pub(super) saw_fork_marker: bool,
    pub(super) search_text: SourceBuckets,
    /// Newest stored message timestamp, of any role (prompts, replies, tools).
    pub(super) last_message_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl SessionMessageSummaryData {
    fn add_message(&mut self, message: &SessionMessageSummary) {
        if let Some(ts) = message.timestamp {
            self.last_message_at = Some(self.last_message_at.map_or(ts, |cur| cur.max(ts)));
        }
        if message.is_fork_marker {
            self.first_user_prompt = None;
            self.saw_fork_marker = true;
        }
        if matches!(message.role, Role::Assistant)
            && let Some(usage) = &message.token_usage
        {
            self.estimated_tokens = self
                .estimated_tokens
                .saturating_add(usage.observed_tokens());
        }
        if !summary_message_is_visible_conversation(message) {
            return;
        }

        self.visible_message_count += 1;
        match message.role {
            Role::User => {
                self.user_message_count += 1;
                if self.first_user_prompt.is_none() {
                    self.first_user_prompt = message.content_text.clone();
                }
            }
            Role::Assistant => self.assistant_message_count += 1,
        }
        if let Some(content) = &message.content_search {
            self.search_text
                .merge(content, INITIAL_TRANSCRIPT_SEARCH_BUDGET_BYTES);
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.last_message_at = match (self.last_message_at, other.last_message_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.visible_message_count = self
            .visible_message_count
            .saturating_add(other.visible_message_count);
        self.user_message_count = self
            .user_message_count
            .saturating_add(other.user_message_count);
        self.assistant_message_count = self
            .assistant_message_count
            .saturating_add(other.assistant_message_count);
        self.estimated_tokens = self.estimated_tokens.saturating_add(other.estimated_tokens);
        if other.saw_fork_marker || self.first_user_prompt.is_none() {
            self.first_user_prompt = other.first_user_prompt;
        }
        self.saw_fork_marker |= other.saw_fork_marker;
        self.search_text
            .merge(&other.search_text, INITIAL_TRANSCRIPT_SEARCH_BUDGET_BYTES);
    }
}

impl<'de> Deserialize<'de> for SessionMessageSummaryData {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_seq(SessionMessageSummaryDataVisitor)
    }
}

struct SessionMessageSummaryDataVisitor;

impl<'de> Visitor<'de> for SessionMessageSummaryDataVisitor {
    type Value = SessionMessageSummaryData;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("session message summary array")
    }

    fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut counts = SessionMessageSummaryData::default();
        loop {
            let Some(message) = seq.next_element_seed(SessionMessageSummarySeed {
                // Keep sampling each turn even after the session-wide index is
                // full. `add_message` retains a bounded head + moving tail.
                content_excerpt_budget: MESSAGE_SEARCH_EXCERPT_BYTES,
            })?
            else {
                break;
            };
            counts.add_message(&message);
        }
        Ok(counts)
    }
}

struct SessionMessageSummarySeed {
    content_excerpt_budget: usize,
}

impl<'de> DeserializeSeed<'de> for SessionMessageSummarySeed {
    type Value = SessionMessageSummary;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(SessionMessageSummaryVisitor {
            content_excerpt_budget: self.content_excerpt_budget,
        })
    }
}

struct SessionMessageSummary {
    role: Role,
    // `/resume` only needs role/display/token metadata for the initial list.
    // Borrowing content as `RawValue` lets serde skip nested content without
    // allocating or walking it. After display metadata is known, we inspect only
    // the raw prefix for old snapshots that predate `display_role`.
    content_starts_with_system_reminder: bool,
    is_fork_marker: bool,
    /// Bounded per-source samples of the content, classified by block type.
    content_search: Option<SourceBuckets>,
    content_text: Option<String>,
    display_role: Option<StoredDisplayRole>,
    token_usage: Option<SessionTokenUsageSummary>,
    timestamp: Option<chrono::DateTime<chrono::Utc>>,
}

impl<'de> Deserialize<'de> for SessionMessageSummary {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(SessionMessageSummaryVisitor {
            content_excerpt_budget: MESSAGE_SEARCH_EXCERPT_BYTES,
        })
    }
}

struct SessionMessageSummaryVisitor {
    content_excerpt_budget: usize,
}

impl<'de> Visitor<'de> for SessionMessageSummaryVisitor {
    type Value = SessionMessageSummary;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("session message summary")
    }

    fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut role: Option<Role> = None;
        let mut content: Option<&'de RawValue> = None;
        let mut display_role: Option<StoredDisplayRole> = None;
        let mut token_usage: Option<SessionTokenUsageSummary> = None;
        let mut timestamp: Option<chrono::DateTime<chrono::Utc>> = None;

        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            match key.as_ref() {
                "role" => {
                    role = Some(map.next_value()?);
                }
                "timestamp" => {
                    timestamp = map.next_value()?;
                }
                "content" => {
                    content = Some(map.next_value()?);
                }
                "display_role" => {
                    display_role = map.next_value()?;
                }
                "token_usage" => {
                    token_usage = map.next_value()?;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }

        let role = role.ok_or_else(|| serde::de::Error::missing_field("role"))?;
        // Inspect explicit fork reminders even when display_role hides them.
        // Decode the text so escaped newlines and block-form content work alike.
        let is_fork_marker = matches!(role, Role::User)
            && content.is_some_and(raw_content_starts_with_system_reminder)
            && content
                .and_then(raw_value_display_text)
                .is_some_and(|text| {
                    text.trim_start()
                        .strip_prefix("<system-reminder>")
                        .is_some_and(|body| {
                            body.trim_start()
                                .starts_with("This session was forked (split) from session ")
                        })
                });
        let conversational_role =
            matches!(display_role, None | Some(StoredDisplayRole::JarvisUser));
        let content_starts_with_system_reminder = matches!(role, Role::User)
            && display_role.is_none()
            && content.is_some_and(raw_content_starts_with_system_reminder);
        let (content_search, content_text) =
            if conversational_role && !content_starts_with_system_reminder {
                (
                    content.and_then(|raw| {
                        classified_search_excerpt(raw, &role, self.content_excerpt_budget)
                    }),
                    content.and_then(raw_value_display_text),
                )
            } else {
                (None, None)
            };
        Ok(SessionMessageSummary {
            role,
            content_starts_with_system_reminder,
            is_fork_marker,
            content_search,
            content_text,
            display_role,
            token_usage,
            timestamp,
        })
    }
}

fn summary_message_is_visible_conversation(message: &SessionMessageSummary) -> bool {
    matches!(
        message.display_role,
        None | Some(StoredDisplayRole::JarvisUser)
    ) && !message.content_starts_with_system_reminder
}

pub(super) fn raw_content_starts_with_system_reminder(raw: &RawValue) -> bool {
    let raw = raw.get().trim_start();
    json_string_raw_starts_with_system_reminder(raw)
        || first_text_field_raw_starts_with_system_reminder(raw)
}

fn json_string_raw_starts_with_system_reminder(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix('"') else {
        return false;
    };

    rest.trim_start().starts_with("<system-reminder>")
}

fn first_text_field_raw_starts_with_system_reminder(raw: &str) -> bool {
    const RAW_SYSTEM_REMINDER_SEARCH_BYTES: usize = 2048;
    let mut end = raw.len().min(RAW_SYSTEM_REMINDER_SEARCH_BYTES);
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let haystack = &raw[..end];
    let mut search_start = 0;
    while let Some(relative_key_idx) = haystack[search_start..].find("\"text\"") {
        let key_idx = search_start + relative_key_idx;
        let previous = haystack[..key_idx]
            .chars()
            .rev()
            .find(|ch| !ch.is_whitespace());
        let after_key = haystack[key_idx + "\"text\"".len()..].trim_start();
        if matches!(previous, Some('{') | Some(','))
            && let Some(after_colon) = after_key.strip_prefix(':')
        {
            return json_string_raw_starts_with_system_reminder(after_colon.trim_start());
        }

        search_start = key_idx + "\"text\"".len();
    }

    false
}

#[derive(Deserialize)]
struct SessionTokenUsageSummary {
    prompt_tokens: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

impl SessionTokenUsageSummary {
    fn observed_tokens(&self) -> usize {
        // Legacy input may already include cache reads and writes. Never add both.
        let prompt = self.prompt_tokens.unwrap_or_else(|| {
            let cached = self
                .cache_read_input_tokens
                .unwrap_or(0)
                .saturating_add(self.cache_creation_input_tokens.unwrap_or(0));
            self.input_tokens.unwrap_or(0).max(cached)
        });
        usize::try_from(prompt.saturating_add(self.output_tokens.unwrap_or(0)))
            .unwrap_or(usize::MAX)
    }
}
