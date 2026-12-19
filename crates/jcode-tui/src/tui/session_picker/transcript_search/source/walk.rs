// Purpose: Walk nested values using inherited roles, block types and forced key origins.
// Invariants: Ignore keys as prose and prevent role tags inside tool and reasoning payloads from promoting those strings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/tests.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
use super::{Sink, Source, role_source};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

pub(crate) struct Walk<'a, S> {
    pub(crate) sink: &'a mut S,
    pub(crate) source: Source,
}

impl<'a, S: Sink> Walk<'a, S> {
    pub(crate) fn new(sink: &'a mut S) -> Self {
        Self {
            sink,
            source: Source::Other,
        }
    }

    fn child(&mut self, source: Source) -> Walk<'_, S> {
        Walk {
            sink: &mut *self.sink,
            source,
        }
    }
}

impl<'de, S: Sink> DeserializeSeed<'de> for Walk<'_, S> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de, S: Sink> Visitor<'de> for Walk<'_, S> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("transcript JSON")
    }
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<(), E> {
        let source = if value.trim_start().starts_with("<system-reminder>") {
            Source::Other
        } else {
            self.source
        };
        self.sink.text(value, source).map_err(E::custom)
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<(), A::Error> {
        let source = self.source;
        while seq.next_element_seed(self.child(source))?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<(), A::Error> {
        let inherited = self.source;
        let mut tagged = inherited;
        while let Some(key) = map.next_key_seed(KeySeed)? {
            let tag = match key {
                Key::Role => map.next_value_seed(TagSeed(role_source))?,
                Key::Type => map.next_value_seed(TagSeed(type_source))?,
                Key::Force(source) => {
                    map.next_value_seed(self.child(source))?;
                    continue;
                }
                Key::Body => {
                    map.next_value_seed(self.child(tagged))?;
                    continue;
                }
                Key::Plain => {
                    // IDs, paths, and timestamps beside a user prompt are not
                    // something the user typed. Never raise them above Other.
                    let source = if tagged.weight() > Source::Other.weight() {
                        Source::Other
                    } else {
                        tagged
                    };
                    map.next_value_seed(self.child(source))?;
                    continue;
                }
            };
            // Tags inside tool payloads or reasoning (for example a tool input
            // containing `"role": "user"`) must not promote that content.
            if let Some(tag) = tag
                && !(tagged.is_low() && tag.weight() > tagged.weight())
            {
                tagged = tag;
            }
        }
        Ok(())
    }
}

fn type_source(kind: &str) -> Option<Source> {
    let kind = kind.to_ascii_lowercase();
    Some(match kind.as_str() {
        "thinking"
        | "redacted_thinking"
        | "reasoning"
        | "reasoning_trace"
        | "agent_reasoning"
        | "agent_reasoning_raw_content" => Source::Thinking,
        "tool_use" | "server_tool_use" | "function_call" | "custom_tool_call" | "tool_call"
        | "local_shell_call" | "web_search_call" => Source::ToolInput,
        "user" | "user_message" => Source::User,
        "assistant" | "agent_message" => Source::Assistant,
        _ if kind.ends_with("_output") || kind.ends_with("_result") => Source::ToolOutput,
        _ => return None,
    })
}

enum Key {
    Role,
    Type,
    Body,
    Plain,
    Force(Source),
}

struct KeySeed;
impl<'de> DeserializeSeed<'de> for KeySeed {
    type Value = Key;
    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<Key, D::Error> {
        de.deserialize_str(self)
    }
}
impl Visitor<'_> for KeySeed {
    type Value = Key;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("object key")
    }
    fn visit_str<E: serde::de::Error>(self, key: &str) -> Result<Key, E> {
        Ok(match key {
            "role" => Key::Role,
            "type" => Key::Type,
            "content" | "text" | "message" | "parts" | "summary" | "value" | "body" | "prompt"
            | "display" => Key::Body,
            "thinking" | "signature" | "encrypted_content" | "reasoning" | "reasoning_content" => {
                Key::Force(Source::Thinking)
            }
            "input" | "arguments" | "tool_input" | "params" | "parameters" => {
                Key::Force(Source::ToolInput)
            }
            "toolUseResult" | "tool_use_result" | "output" | "tool_output" | "stdout"
            | "stderr" => Key::Force(Source::ToolOutput),
            // Tool-call intent labels are the agent's own one-line summary of
            // what it is doing, so they rank above assistant prose and far
            // above the raw arguments around them.
            "intent" => Key::Force(Source::Intent),
            "meta" | "metadata" => Key::Force(Source::Other),
            _ => Key::Plain,
        })
    }
}

/// Reads a string tag value. Non-string values are skipped.
struct TagSeed(fn(&str) -> Option<Source>);
impl<'de> DeserializeSeed<'de> for TagSeed {
    type Value = Option<Source>;
    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        de.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for TagSeed {
    type Value = Option<Source>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("tag")
    }
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok((self.0)(value))
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
}
