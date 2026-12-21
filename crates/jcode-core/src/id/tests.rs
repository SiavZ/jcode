// Purpose: Exercise generated ID recognition, name extraction, icon portability and concurrent session allocation.
// Invariants: Force competing cursor advances and require the last free identity to be found. Reserve the bee for swarm use.
// Outbound module/file tree:
// crates/jcode-core/src/id/tests.rs
// └── crates/jcode-core/src/id.rs
use super::*;

#[test]
fn generated_session_id_detection() {
    let isolated = "session_exec-fox_1790191044353_621ff7b98fbf962b";
    assert!(is_generated_session_id(isolated));
    assert_eq!(extract_session_name(isolated), Some("fox"));
    assert!(is_generated_session_id(
        "session_butterfly_1790191044353_621ff7b98fbf962b"
    ));
    assert!(is_generated_session_id("session_fox_1234567890"));
    let (full_id, _) = new_memorable_session_id();
    assert!(is_generated_session_id(&full_id));
    assert!(!is_generated_session_id("fox"));
    assert!(!is_generated_session_id("session_fox"));
    assert!(!is_generated_session_id("session_fox_abc"));
    assert!(!is_generated_session_id("session_fox_1234567890_xyz"));
    assert!(!is_generated_session_id("session_fox_1234567890_ab_cd"));
    assert!(!is_generated_session_id("imported_codex_123"));
    assert!(!is_generated_session_id("fix the reload bug"));
}

#[test]
fn test_new_memorable_session_id() {
    let (full_id, short_name) = new_memorable_session_id();

    // Full ID should start with "session_"
    assert!(full_id.starts_with("session_"));

    // Short name should be non-empty
    assert!(!short_name.is_empty());

    // Full ID should contain the short name
    assert!(full_id.contains(&short_name));

    // Short name should have a specific icon (not default)
    let icon = session_icon(&short_name);
    assert_ne!(
        icon, "💫",
        "Name '{}' should have a specific icon",
        short_name
    );
}

#[test]
fn test_extract_session_name() {
    assert_eq!(extract_session_name("session_fox_1234567890"), Some("fox"));
    assert_eq!(
        extract_session_name("session_fox_1234567890_deadbeefcafebabe"),
        Some("fox")
    );
    assert_eq!(
        extract_session_name("session_blue-whale_1234567890"),
        Some("blue-whale")
    );
    assert_eq!(
        extract_session_name("session_blue-whale_1234567890_deadbeefcafebabe"),
        Some("blue-whale")
    );
    assert_eq!(
        extract_session_name("session_1234567890_9876543210"),
        Some("1234567890")
    );
    assert_eq!(extract_session_name("invalid"), None);
    assert_eq!(extract_session_name("session_"), None);
}

#[test]
fn test_unique_session_ids() {
    let ids: std::collections::HashSet<String> =
        (0..512).map(|_| new_memorable_session_id().0).collect();
    assert_eq!(
        ids.len(),
        512,
        "session IDs should stay unique in tight bursts"
    );
}

#[test]
fn test_all_names_have_icons() {
    for (name, expected_icon) in SESSION_NAMES {
        let icon = session_icon(name);
        assert_eq!(icon, *expected_icon, "Icon mismatch for '{}'", name);
        assert_ne!(icon, "💫", "Name '{}' should have a specific icon", name);
    }
}

#[test]
fn session_identity_pool_is_expanded_and_reserves_bee_for_swarm() {
    assert_eq!(SESSION_NAMES.len(), 125);
    assert!(
        SESSION_NAMES
            .iter()
            .all(|(name, icon)| *name != "bee" && *icon != "🐝"),
        "the bee identity must remain reserved for the global swarm marker"
    );
    assert_eq!(session_icon("bee"), "💫");
}

#[test]
fn avoiding_allocator_uses_every_available_identity_before_reuse() {
    let mut used = HashSet::new();
    for _ in 0..SESSION_NAMES.len() {
        let (_, name) = new_memorable_session_id_avoiding(&used);
        assert!(used.insert(name), "allocator reused an available identity");
    }
    assert_eq!(used.len(), SESSION_NAMES.len());

    // Exhaustion must degrade to reuse rather than blocking session creation.
    let (id, reused) = new_memorable_session_id_avoiding(&used);
    assert!(id.starts_with(&format!("session_{reused}_")));
    assert!(used.contains(&reused));
}

#[test]
fn avoiding_allocator_finds_the_last_free_identity_while_others_advance_the_cursor() {
    let free_index = SESSION_NAMES.len() / 2;
    let free = SESSION_NAMES[free_index].0;
    let used: HashSet<String> = SESSION_NAMES
        .iter()
        .map(|(word, _)| word.to_string())
        .filter(|word| word != free)
        .collect();
    let cursor = AtomicUsize::new(0);
    let mut advanced = false;
    let name = select_available_session_name(&used, &cursor, |index| {
        if index + 1 == free_index && !advanced {
            // Simulate another creator consuming the sole free candidate
            // between this creator's candidate checks, independent of CPU scheduling.
            cursor.fetch_add(1, Ordering::Relaxed);
            advanced = true;
        }
    });
    assert!(advanced, "the competing cursor advance must occur");
    assert_eq!(name, free, "reused an occupied identity while one was free");
}

/// Returns true for emoji that commonly fail to render as a single glyph on
/// older terminal fonts or in window titles: ZWJ sequences (split into
/// pieces), codepoints added in Unicode 13.0 or later (rendered as tofu
/// boxes on fonts that predate them), and VS16 variation sequences
/// (text-default codepoints + U+FE0F, which macOS window/tab title fonts
/// render as monochrome outlines or tofu because the title renderer
/// ignores the emoji-presentation selector - the Ghostty-on-macOS bug).
/// We avoid a broad block range here because the Supplemental Symbols
/// block mixes safe Unicode 11/12 emoji (otter, sloth) with risky Unicode
/// 13+ ones (mammoth, beaver), so we list the unsafe codepoints
/// explicitly.
fn is_fragile_emoji(emoji: &str) -> bool {
    // Unicode 13.0+ additions in the Supplemental Symbols block (U+1F900..U+1F9FF).
    const UNSAFE_SUPPLEMENTAL: &[u32] = &[
        0x1F9A3, // 🦣 mammoth (13.0)
        0x1F9A4, // 🦤 dodo (13.0)
        0x1F9AB, // 🦫 beaver (13.0)
        0x1F9AC, // 🦬 bison (13.0)
        0x1F9AD, // 🦭 seal (13.0)
    ];
    emoji.chars().any(|c| {
        let cp = c as u32;
        c == '\u{200D}'
            // VS16: emoji needing it are text-default and misrender in titles.
            || c == '\u{FE0F}'
            // Symbols and Pictographs Extended-A (entirely Unicode 13+).
            || (0x1FA70..=0x1FAFF).contains(&cp)
            || UNSAFE_SUPPLEMENTAL.contains(&cp)
    })
}

#[test]
fn session_icons_render_as_single_safe_glyphs() {
    for (name, emoji) in SESSION_NAMES {
        assert!(
            !is_fragile_emoji(emoji),
            "session name '{}' uses fragile emoji '{}' (ZWJ or Unicode 13+); \
             pick a single widely-supported codepoint instead",
            name,
            emoji
        );
    }
}

#[test]
fn session_names_and_icons_are_unique() {
    let mut names = std::collections::HashSet::new();
    let mut icons = std::collections::HashSet::new();
    for (name, emoji) in SESSION_NAMES {
        assert!(names.insert(*name), "duplicate session name '{}'", name);
        assert!(
            icons.insert(*emoji),
            "duplicate session icon '{}' (reused by '{}')",
            emoji,
            name
        );
    }
}

#[test]
fn server_icons_render_as_single_safe_glyphs() {
    for (name, emoji) in SERVER_MODIFIERS {
        assert!(
            !is_fragile_emoji(emoji),
            "server name '{}' uses fragile emoji '{}' (ZWJ or Unicode 13+); \
             pick a single widely-supported codepoint instead",
            name,
            emoji
        );
    }
}

#[test]
fn test_new_memorable_server_id() {
    let (full_id, short_name) = new_memorable_server_id();

    // Full ID should start with "server_"
    assert!(full_id.starts_with("server_"));

    // Short name should be non-empty
    assert!(!short_name.is_empty());

    // Full ID should contain the short name
    assert!(full_id.contains(&short_name));

    // Short name should have a specific icon (not default)
    let icon = server_icon(&short_name);
    assert_ne!(
        icon, "🔮",
        "Modifier '{}' should have a specific icon",
        short_name
    );
}

#[test]
fn test_extract_server_name() {
    assert_eq!(
        extract_server_name("server_blazing_1234567890"),
        Some("blazing")
    );
    assert_eq!(
        extract_server_name("server_blazing_1234567890_deadbeefcafebabe"),
        Some("blazing")
    );
    assert_eq!(
        extract_server_name("server_rising_1234567890"),
        Some("rising")
    );
    assert_eq!(extract_server_name("invalid"), None);
    assert_eq!(extract_server_name("server_"), None);
}

#[test]
fn test_unique_server_ids() {
    let ids: std::collections::HashSet<String> =
        (0..256).map(|_| new_memorable_server_id().0).collect();
    assert_eq!(
        ids.len(),
        256,
        "server IDs should stay unique in tight bursts"
    );
}

#[test]
fn test_all_modifiers_have_icons() {
    for (name, expected_icon) in SERVER_MODIFIERS {
        let icon = server_icon(name);
        assert_eq!(icon, *expected_icon, "Icon mismatch for '{}'", name);
        assert_ne!(
            icon, "🔮",
            "Modifier '{}' should have a specific icon",
            name
        );
    }
}
