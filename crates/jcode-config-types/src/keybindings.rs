// Purpose: Compare platform bindings and report asymmetry or unconfirmed automatic translations.
// Invariants: Check both platforms and suppress warnings when both sides are unbound.
// Outbound module/file tree:
// crates/jcode-config-types/src/keybindings.rs
// └── crates/jcode-config-types/src/keybindings/registry.rs
// Inbound consuming file tree:
// crates/jcode-config-types/src/keybindings.rs
// ├── crates/jcode-config-types/src/lib.rs
// └── crates/jcode-tui/src/tui/keybind.rs
//! Per-platform keybinding default registry, provenance metadata, and a
//! validation/"check" layer.
//!
//! Historically jcode used a single shared list of default keybindings for
//! every platform, and macOS support was implemented purely as a runtime
//! translation layer (mapping Option-inserted Unicode characters and `Cmd`
//! fallbacks back onto the shared `Alt`/`Ctrl` defaults).
//!
//! This module splits the defaults into two explicit lists, one for macOS and
//! one for everything else (Windows/Linux), and records *how each default was
//! chosen* so we can tell the difference between:
//!
//! * a binding a developer explicitly decided should be the default on that
//!   platform ([`KeybindingProvenance::Dev`]),
//! * a binding an AI agent picked ([`KeybindingProvenance::Ai`]), and
//! * a binding that was derived programmatically, e.g. auto-translated from the
//!   other platform's binding ([`KeybindingProvenance::Automatic`]).
//!
//! The [`validate_keybinding_defaults`] check layer surfaces warnings when the
//! two lists drift apart: a binding bound on one platform but missing on the
//! other, or an auto-translated default that nobody has confirmed as an
//! explicit choice yet.

mod registry;
pub use registry::*;

/// The kind of problem the check layer detected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeybindingIssueKind {
    /// Bound on one platform but missing on the other.
    Asymmetric {
        /// The platform that *does* have a binding.
        bound_on: KeybindingPlatform,
    },
    /// An auto-translated default that hasn't been confirmed as an explicit
    /// choice, while the counterpart platform *was* chosen explicitly.
    UnconfirmedAutomatic {
        /// The platform whose default is auto-derived.
        platform: KeybindingPlatform,
    },
}

/// A single diagnostic emitted by [`validate_keybinding_defaults`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeybindingIssue {
    /// The action id this issue concerns.
    pub id: &'static str,
    /// What kind of problem was found.
    pub kind: KeybindingIssueKind,
    /// A human-readable warning message.
    pub message: String,
}

/// The check layer.
///
/// Compares the macOS and Other default lists and returns a warning for every
/// place they drift apart:
///
/// * **Asymmetry** - a binding exists for one platform but not the other. This
///   catches the case where you add a binding on Linux but forget macOS (or
///   vice-versa).
/// * **Unconfirmed auto-translation** - one platform's default is
///   [`KeybindingProvenance::Automatic`] while the other was chosen explicitly
///   ([`Dev`](KeybindingProvenance::Dev)/[`Ai`](KeybindingProvenance::Ai)). The
///   binding works, but nobody has confirmed it is the *right* default for that
///   platform, so it is flagged for review.
pub fn validate_keybinding_defaults() -> Vec<KeybindingIssue> {
    validate_defaults(KEYBINDING_DEFAULTS)
}

fn validate_defaults(defaults: &[KeybindingDefault]) -> Vec<KeybindingIssue> {
    let mut issues = Vec::new();

    for entry in defaults {
        let macos_bound = entry.macos.is_bound();
        let other_bound = entry.other.is_bound();

        match (macos_bound, other_bound) {
            (true, false) => issues.push(asymmetry_issue(entry, KeybindingPlatform::MacOs)),
            (false, true) => issues.push(asymmetry_issue(entry, KeybindingPlatform::Other)),
            (true, true) => {
                // Both bound: flag an auto-translated default whose counterpart
                // was an explicit choice, so it can be confirmed or corrected.
                for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
                    let here = entry.platform(platform);
                    let there = entry.platform(platform.counterpart());
                    if here.provenance == KeybindingProvenance::Automatic
                        && there.provenance.is_explicit()
                    {
                        issues.push(unconfirmed_automatic_issue(entry, platform));
                    }
                }
            }
            (false, false) => {}
        }
    }

    issues
}

fn asymmetry_issue(entry: &KeybindingDefault, bound_on: KeybindingPlatform) -> KeybindingIssue {
    let missing_on = bound_on.counterpart();
    let bound = entry.platform(bound_on);
    KeybindingIssue {
        id: entry.id,
        kind: KeybindingIssueKind::Asymmetric { bound_on },
        message: format!(
            "`{id}` ({desc}) is bound on {bound_label} (`{binding}`, {prov}) but has no default on {missing_label}. \
Add an explicit binding for {missing_label}, mark it auto-translated, or mark it intentionally unbound.",
            id = entry.id,
            desc = entry.description,
            bound_label = bound_on.label(),
            binding = bound.binding,
            prov = bound.provenance.label(),
            missing_label = missing_on.label(),
        ),
    }
}

fn unconfirmed_automatic_issue(
    entry: &KeybindingDefault,
    platform: KeybindingPlatform,
) -> KeybindingIssue {
    let here = entry.platform(platform);
    let there = entry.platform(platform.counterpart());
    KeybindingIssue {
        id: entry.id,
        kind: KeybindingIssueKind::UnconfirmedAutomatic { platform },
        message: format!(
            "`{id}` ({desc}) default for {here_label} (`{here_binding}`) is auto-translated from {there_label}'s `{there_binding}` ({there_prov}). \
Confirm it as the intended default for {here_label} (dev/ai) or adjust it.",
            id = entry.id,
            desc = entry.description,
            here_label = platform.label(),
            here_binding = here.binding,
            there_label = platform.counterpart().label(),
            there_binding = there.binding,
            there_prov = there.provenance.label(),
        ),
    }
}

/// A human-readable report of every default binding and its provenance, for both
/// platforms. Useful for `/config`-style surfaces and debugging.
pub fn keybinding_defaults_report() -> String {
    let mut out = String::new();
    out.push_str("Keybinding defaults (macOS | Windows/Linux):\n");
    for entry in KEYBINDING_DEFAULTS {
        out.push_str(&format!(
            "  {id:<20} {mac:<16} ({mac_prov})  |  {other:<16} ({other_prov})\n",
            id = entry.id,
            mac = display_binding(entry.macos.binding),
            mac_prov = entry.macos.provenance.label(),
            other = display_binding(entry.other.binding),
            other_prov = entry.other.provenance.label(),
        ));
    }

    let issues = validate_keybinding_defaults();
    if issues.is_empty() {
        out.push_str("\nNo keybinding default asymmetries detected.\n");
    } else {
        out.push_str(&format!("\n{} warning(s):\n", issues.len()));
        for issue in issues {
            out.push_str(&format!("  - {}\n", issue.message));
        }
    }
    out
}

fn display_binding(binding: &str) -> String {
    if is_bound_value(binding) {
        binding.to_string()
    } else {
        "(unbound)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_id_is_unique() {
        let mut seen = std::collections::HashSet::new();
        for entry in KEYBINDING_DEFAULTS {
            assert!(
                seen.insert(entry.id),
                "duplicate keybinding id: {}",
                entry.id
            );
        }
    }

    #[test]
    fn baseline_defaults_have_no_warnings() {
        // The shipped baseline is a clean slate: matched, explicit choices.
        let issues = validate_keybinding_defaults();
        assert!(
            issues.is_empty(),
            "expected no baseline warnings, got: {:#?}",
            issues
        );
    }

    #[test]
    fn detects_asymmetric_binding() {
        let defaults = &[KeybindingDefault {
            id: "example",
            description: "Example action",
            macos: PlatformDefault::dev("alt+x"),
            other: PlatformDefault::unbound(KeybindingProvenance::Automatic),
        }];
        let issues = validate_defaults(defaults);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            KeybindingIssueKind::Asymmetric {
                bound_on: KeybindingPlatform::MacOs
            }
        );
    }

    #[test]
    fn detects_asymmetric_binding_other_direction() {
        // Add a binding on Linux/Windows but forget macOS -> warn.
        let defaults = &[KeybindingDefault {
            id: "example",
            description: "Example action",
            macos: PlatformDefault::unbound(KeybindingProvenance::Dev),
            other: PlatformDefault::dev("ctrl+x"),
        }];
        let issues = validate_defaults(defaults);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            KeybindingIssueKind::Asymmetric {
                bound_on: KeybindingPlatform::Other
            }
        );
    }

    #[test]
    fn detects_unconfirmed_auto_translation() {
        // Dev chose a Linux binding; macOS got an auto-translation that hasn't
        // been confirmed -> warn so the dev can promote or adjust it.
        let defaults = &[KeybindingDefault {
            id: "example",
            description: "Example action",
            macos: PlatformDefault::auto("alt+x"),
            other: PlatformDefault::dev("alt+x"),
        }];
        let issues = validate_defaults(defaults);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            KeybindingIssueKind::UnconfirmedAutomatic {
                platform: KeybindingPlatform::MacOs
            }
        );
    }

    #[test]
    fn confirmed_explicit_per_platform_bindings_are_quiet() {
        // Different bindings per platform, both explicit -> no warning.
        let defaults = &[KeybindingDefault {
            id: "example",
            description: "Example action",
            macos: PlatformDefault::dev("cmd+x"),
            other: PlatformDefault::ai("ctrl+x"),
        }];
        assert!(validate_defaults(defaults).is_empty());
    }

    #[test]
    fn both_automatic_is_not_flagged_as_unconfirmed() {
        // If neither side is an explicit choice, there is no explicit
        // counterpart to confirm against, so stay quiet.
        let defaults = &[KeybindingDefault {
            id: "example",
            description: "Example action",
            macos: PlatformDefault::auto("alt+x"),
            other: PlatformDefault::auto("alt+x"),
        }];
        assert!(validate_defaults(defaults).is_empty());
    }

    #[test]
    fn default_binding_lookup_matches_platform() {
        assert_eq!(
            default_binding("workspace_left", KeybindingPlatform::MacOs),
            Some("alt+h")
        );
        assert_eq!(
            default_binding("scroll_up_fallback", KeybindingPlatform::Other),
            Some("")
        );
        assert_eq!(
            default_binding("scroll_to_bottom", KeybindingPlatform::MacOs),
            Some("ctrl+end, alt+q")
        );
        assert_eq!(
            default_binding("does_not_exist", KeybindingPlatform::Other),
            None
        );
    }
}
