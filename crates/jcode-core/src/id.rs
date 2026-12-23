// Purpose: Generate timestamped random IDs and select human-readable session names and icons.
// Invariants: Scan for an unused name after concurrent cursor advances before allowing reuse. Accept legacy and random-suffixed session IDs.
// Outbound module/file tree:
// crates/jcode-core/src/id.rs
// ├── crates/jcode-core/src/id/tests.rs
// ├── external: chrono [runtime]
// └── external: rand [runtime]
// Inbound consuming file tree:
// crates/jcode-core/src/id.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/tool/ask_user.rs
// ├── crates/jcode-app-core/src/tool/ask_user_tests.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-core/src/id/tests.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-provider-core/src/chat_tool_calls.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/tests/identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// └── crates/jcode-tui/src/tui/ui_tests/compact_agent_dms.rs
use chrono::Utc;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn new_id(prefix: &str) -> String {
    let ts = Utc::now().timestamp_millis();
    let rand: u64 = rand::random();
    format!("{}_{}_{}", prefix, ts, rand)
}

/// Server/location names with their icons.
///
/// Servers now use location nouns while sessions use client/entity nouns,
/// producing names like "harbor fox" or "observatory otter".
///
/// Icon constraints match `SESSION_NAMES`: single codepoints with default
/// emoji presentation (no VS16), see the comment there.
const SERVER_MODIFIERS: &[(&str, &str)] = &[
    // Natural places
    ("cove", "🌊"),
    ("grove", "🌳"),
    ("meadow", "🌾"),
    ("marsh", "🌿"),
    ("lake", "🛶"),
    ("river", "🚣"),
    ("creek", "💧"),
    ("brook", "💧"),
    ("cliff", "🧗"),
    ("peak", "🗻"),
    ("summit", "🚠"),
    ("forest", "🌲"),
    ("garden", "🌷"),
    ("island", "🌴"),
    ("desert", "🌵"),
    ("beach", "🏄"),
    // Built places
    ("harbor", "⚓"),
    ("camp", "⛺"),
    ("forge", "🔥"),
    ("citadel", "🏯"),
    ("station", "🚉"),
    ("observatory", "🔭"),
    ("workshop", "🔨"),
    ("lighthouse", "🗼"),
    ("temple", "⛪"),
    ("castle", "🏰"),
    ("bridge", "🌉"),
    ("fountain", "⛲"),
    ("stadium", "🎪"),
    ("factory", "🏭"),
    ("pagoda", "🛕"),
    ("hut", "🛖"),
];

/// Session/client names with their icons.
const SESSION_NAMES: &[(&str, &str)] = &[
    // Animals, nature companions, and client entities. Every emoji here is a single, widely-supported
    // codepoint (Unicode <= 12.0, no ZWJ sequences) with *default emoji
    // presentation* (no VS16 / U+FE0F needed). Text-default codepoints that rely
    // on VS16 render as monochrome outlines or tofu in macOS window titles
    // (Ghostty/Terminal tab and titlebar fonts ignore the selector), so they are
    // banned by `session_icons_render_as_single_safe_glyphs`.
    ("ant", "🐜"),
    ("bat", "🦇"),
    ("bird", "🐦"),
    ("bug", "🐛"),
    ("cat", "🐱"),
    ("chicken", "🐔"),
    ("chick", "🐥"),
    ("chipmunk", "🌰"),
    ("cow", "🐄"),
    ("crocodile", "🐊"),
    ("cricket", "🦗"),
    ("dog", "🐕"),
    ("dove", "🤍"),
    ("eagle", "🦅"),
    ("fish", "🐟"),
    ("fox", "🦊"),
    ("giraffe", "🦒"),
    ("hamster", "🐹"),
    ("ladybug", "🐞"),
    ("lobster", "🦞"),
    ("mosquito", "🦟"),
    ("owl", "🦉"),
    ("ox", "🐂"),
    ("pig", "🐷"),
    ("rat", "🐀"),
    ("ram", "🐏"),
    ("rooster", "🐓"),
    ("shrimp", "🦐"),
    ("sauropod", "🦕"),
    ("blowfish", "🐡"),
    ("buffalo", "🐃"),
    ("butterfly", "🦋"),
    ("badger", "🦡"),
    ("bear", "🐻"),
    ("crab", "🦀"),
    ("deer", "🦌"),
    ("duck", "🦆"),
    ("frog", "🐸"),
    ("goat", "🐐"),
    ("lion", "🦁"),
    ("wolf", "🐺"),
    ("horse", "🐴"),
    ("koala", "🐨"),
    ("llama", "🦙"),
    ("mouse", "🐭"),
    ("otter", "🦦"),
    ("panda", "🐼"),
    ("peacock", "🦚"),
    ("penguin", "🐧"),
    ("shark", "🦈"),
    ("sheep", "🐑"),
    ("sloth", "🦥"),
    ("snail", "🐌"),
    ("snake", "🐍"),
    ("spider", "🧶"),
    ("squid", "🦑"),
    ("swan", "🦢"),
    ("t-rex", "🦖"),
    ("tiger", "🐯"),
    ("turkey", "🦃"),
    ("whale", "🐋"),
    ("turtle", "🐢"),
    ("rabbit", "🐰"),
    ("parrot", "🦜"),
    ("jaguar", "🐆"),
    ("lizard", "🦎"),
    ("monkey", "🐒"),
    ("gorilla", "🦍"),
    ("orangutan", "🦧"),
    ("camel", "🐫"),
    ("elephant", "🐘"),
    ("rhino", "🦏"),
    ("hippo", "🦛"),
    ("boar", "🐗"),
    ("unicorn", "🦄"),
    ("kangaroo", "🦘"),
    ("hedgehog", "🦔"),
    ("skunk", "🦨"),
    ("raccoon", "🦝"),
    ("flamingo", "🦩"),
    ("dolphin", "🐬"),
    ("octopus", "🐙"),
    ("scorpion", "🦂"),
    ("zebra", "🦓"),
    ("stallion", "🐎"),
    ("dromedary", "🐪"),
    ("hog", "🐖"),
    ("kitten", "🐈"),
    ("poodle", "🐩"),
    ("hare", "🐇"),
    ("vole", "🐁"),
    ("dragon", "🐉"),
    ("humpback", "🐳"),
    ("guppy", "🐠"),
    ("nautilus", "🐚"),
    ("hatchling", "🐣"),
    ("wyvern", "🐲"),
    ("calf", "🐮"),
    ("macaque", "🐵"),
    ("tigress", "🐅"),
    // Additional terminal-safe identities. These deliberately stay on Unicode
    // 12 or older so they work in terminal tabs and window titles without a
    // bundled emoji font. `bee` is intentionally absent: 🐝 is reserved for the
    // global swarm marker rather than an individual client.
    ("puppy", "🐶"),
    ("duckling", "🐤"),
    ("mizaru", "🙈"),
    ("kikazaru", "🙉"),
    ("iwazaru", "🙊"),
    ("retriever", "🦮"),
    ("pawprint", "🐾"),
    ("piglet", "🐽"),
    ("bonehound", "🦴"),
    ("sabertooth", "🦷"),
    ("microbe", "🦠"),
    ("mushroom", "🍄"),
    ("cactus", "🌵"),
    ("clover", "🍀"),
    ("sunflower", "🌻"),
    ("hibiscus", "🌺"),
    ("blossom", "🌸"),
    ("daisy", "🌼"),
    ("tulip", "🌷"),
    ("rose", "🌹"),
    ("maple", "🍁"),
    ("seedling", "🌱"),
    ("evergreen", "🌲"),
    ("palmtree", "🌴"),
    ("herb", "🌿"),
];

fn session_name_cursor() -> &'static AtomicUsize {
    static CURSOR: OnceLock<AtomicUsize> = OnceLock::new();
    CURSOR.get_or_init(|| AtomicUsize::new((rand::random::<u64>() as usize) % SESSION_NAMES.len()))
}

/// Get an emoji icon for a session/client name word.
pub fn session_icon(name: &str) -> &'static str {
    SESSION_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, icon)| *icon)
        .unwrap_or("💫")
}

/// Get an emoji icon for a server/location name word.
pub fn server_icon(name: &str) -> &'static str {
    SERVER_MODIFIERS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, icon)| *icon)
        .unwrap_or("🔮")
}

/// Generate a memorable server name using a location noun.
/// Returns (full_id, short_name) where:
/// - full_id is the storage identifier like "server_blazing_1234567890_deadbeefcafebabe"
/// - short_name is the memorable part like "blazing"
pub fn new_memorable_server_id() -> (String, String) {
    let ts = Utc::now().timestamp_millis();
    let rand: u64 = rand::random();

    // Use the random value to pick a location noun.
    let idx = (rand as usize) % SERVER_MODIFIERS.len();
    let (word, _) = SERVER_MODIFIERS[idx];

    let short_name = word.to_string();
    let full_id = format!("server_{}_{ts}_{rand:016x}", word);

    (full_id, short_name)
}

/// Try to extract the memorable name from a server ID
/// e.g., "server_blazing_1234567890_deadbeefcafebabe" -> Some("blazing")
#[cfg(test)]
pub fn extract_server_name(server_id: &str) -> Option<&str> {
    if let Some(rest) = server_id.strip_prefix("server_")
        && let Some(pos) = rest.find('_')
    {
        return Some(&rest[..pos]);
    }
    None
}

/// Generate a memorable session name
/// Returns (full_id, short_name) where:
/// - full_id is the storage identifier like "session_fox_1234567890_deadbeefcafebabe"
/// - short_name is the memorable part like "fox"
pub fn new_memorable_session_id() -> (String, String) {
    new_memorable_session_id_avoiding(&HashSet::new())
}

/// Generate a memorable session identity that avoids names already held by
/// active sessions. A process-wide atomic cursor gives concurrent creators
/// distinct candidates, while `used_names` preserves uniqueness across server
/// reloads by excluding identities discovered from active-session markers.
///
/// When every portable identity is occupied, allocation gracefully wraps and
/// permits reuse rather than preventing session creation.
pub fn new_memorable_session_id_avoiding(used_names: &HashSet<String>) -> (String, String) {
    let ts = Utc::now().timestamp_millis();
    let rand: u64 = rand::random();

    let word = select_available_session_name(used_names, session_name_cursor(), |_| {});

    let short_name = word.to_string();
    // The durable location must survive deep links, app reinstalls, and
    // switching devices. A legacy host must never be woken to resume these.
    let location = if jcode_env::var("JCODE_MOBILE_EXECUTION").as_deref() == Ok("1") {
        "exec-"
    } else {
        ""
    };
    let full_id = format!("session_{location}{word}_{ts}_{rand:016x}");

    (full_id, short_name)
}

fn select_available_session_name(
    used_names: &HashSet<String>,
    cursor: &AtomicUsize,
    mut after_candidate: impl FnMut(usize),
) -> &'static str {
    (0..SESSION_NAMES.len())
        .find_map(|_| {
            let idx = cursor.fetch_add(1, Ordering::Relaxed) % SESSION_NAMES.len();
            let (word, _) = SESSION_NAMES[idx];
            // A competing allocator can advance the cursor before our next check.
            // The no-op production callback lets the regression test force that interleaving.
            after_candidate(idx);
            (!used_names.contains(word)).then_some(word)
        })
        // Concurrent creators advance the shared cursor between our steps, so the loop above can
        // skip every free name; scan deterministically before falling back to reuse.
        .or_else(|| {
            SESSION_NAMES
                .iter()
                .map(|(word, _)| *word)
                .find(|word| !used_names.contains(*word))
        })
        .unwrap_or_else(|| {
            let idx = cursor.fetch_add(1, Ordering::Relaxed) % SESSION_NAMES.len();
            SESSION_NAMES[idx].0
        })
}

/// Try to extract the memorable name from a session ID
/// e.g., "session_fox_1234567890_deadbeefcafebabe" -> Some("fox")
pub fn extract_session_name(session_id: &str) -> Option<&str> {
    if let Some(rest) = session_id.strip_prefix("session_") {
        // Session names are the first token after the prefix.
        // This supports both old IDs (session_name_ts) and new IDs
        // with an added random suffix (session_name_ts_rand).
        if let Some(pos) = rest.find('_') {
            let name = &rest[..pos];
            return Some(name.strip_prefix("exec-").unwrap_or(name));
        }
    }
    None
}

/// True when `value` has the exact shape of a generated storage session id:
/// `session_<name>_<millis>` or `session_<name>_<millis>_<hex>`.
///
/// Such ids are never valid short names or titles, so callers resolving a
/// user query can skip expensive fuzzy scans when the id is not on disk.
pub fn is_generated_session_id(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("session_") else {
        return false;
    };
    let mut parts = rest.split('_');
    let (Some(name), Some(ts)) = (parts.next(), parts.next()) else {
        return false;
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return false;
    }
    if ts.len() < 10 || !ts.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, _) => true,
        (Some(rand), None) => !rand.is_empty() && rand.bytes().all(|b| b.is_ascii_hexdigit()),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
