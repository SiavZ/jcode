// Purpose: Exercise the login decision table across all capability combinations and check serialized probes.
// Invariants: Keep unknown capabilities optimistic and exclude user paths and environment values from telemetry.
// Outbound module/file tree:
// crates/jcode-base/src/auth/env_facts/tests.rs
// ├── crates/jcode-base/src/auth/env_facts.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

/// Build facts for a test case without probing the host.
fn facts(tty: Tri, browser: Tri, loopback: Tri, writable: Tri, container: Tri) -> EnvFacts {
    EnvFacts {
        tty,
        browser,
        loopback_bind: loopback,
        config_writable: writable,
        container,
        proxy: Tri::No,
    }
}

#[test]
fn unknown_is_always_optimistic() {
    // The whole probe rests on this: an inconclusive answer must never be
    // the reason a user gets a worse login flow.
    assert!(Tri::Unknown.is_probably());
    assert!(Tri::Yes.is_probably());
    assert!(!Tri::No.is_probably());
    assert!(!Tri::Unknown.is_definitely_not());

    let all_unknown = facts(
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
    );
    assert_eq!(
        all_unknown.preferred_auth_method(),
        AuthMethodChoice::OAuthLoopback,
        "a fully inconclusive probe must still offer the best flow"
    );
}

#[test]
fn method_selection_covers_the_documented_table() {
    // Ordered most-blocking first, matching `preferred_auth_method`.
    let cases = [
        (
            facts(Tri::Yes, Tri::Yes, Tri::Yes, Tri::No, Tri::No),
            AuthMethodChoice::BlockedConfigUnwritable,
        ),
        (
            facts(Tri::No, Tri::Yes, Tri::Yes, Tri::Yes, Tri::No),
            AuthMethodChoice::ApiKeyNonInteractive,
        ),
        (
            // Container with a *confirmed* browser (e.g. SSH with X
            // forwarding): keep the best flow rather than downgrading a
            // user whose browser demonstrably works.
            facts(Tri::Yes, Tri::Yes, Tri::Yes, Tri::Yes, Tri::Yes),
            AuthMethodChoice::OAuthLoopback,
        ),
        (
            // Container with no confirmed browser: a redirect would land on
            // the wrong machine, so carry a code across instead.
            facts(Tri::Yes, Tri::Unknown, Tri::Yes, Tri::Yes, Tri::Yes),
            AuthMethodChoice::DeviceCode,
        ),
        (
            facts(Tri::Yes, Tri::No, Tri::Yes, Tri::Yes, Tri::No),
            AuthMethodChoice::DeviceCode,
        ),
        (
            facts(Tri::Yes, Tri::Yes, Tri::No, Tri::Yes, Tri::No),
            AuthMethodChoice::OAuthPasteCallback,
        ),
        (
            facts(Tri::Yes, Tri::Yes, Tri::Yes, Tri::Yes, Tri::No),
            AuthMethodChoice::OAuthLoopback,
        ),
    ];
    for (facts, expected) in cases {
        assert_eq!(
            facts.preferred_auth_method(),
            expected,
            "unexpected method for {facts:?}"
        );
    }
}

#[test]
fn every_env_fact_combination_yields_a_usable_choice() {
    // Exhaustive over the whole 3^5 fact space: no combination may produce
    // a choice with no path forward. `BlockedConfigUnwritable` counts as a
    // path because it carries a precondition message telling the user what
    // to fix.
    let tri = [Tri::Yes, Tri::No, Tri::Unknown];
    let mut seen = std::collections::BTreeSet::new();
    for tty in tri {
        for browser in tri {
            for loopback in tri {
                for writable in tri {
                    for container in tri {
                        let f = facts(tty, browser, loopback, writable, container);
                        let choice = f.preferred_auth_method();
                        seen.insert(choice.label());
                        if choice == AuthMethodChoice::BlockedConfigUnwritable {
                            assert!(
                                choice.precondition_message().is_some(),
                                "a blocking choice must explain itself"
                            );
                        }
                    }
                }
            }
        }
    }
    // Every authored method must be reachable under some environment.
    // An unreachable method is dead code that will rot.
    for method in [
        AuthMethodChoice::OAuthLoopback,
        AuthMethodChoice::OAuthPasteCallback,
        AuthMethodChoice::DeviceCode,
        AuthMethodChoice::ApiKeyNonInteractive,
        AuthMethodChoice::BlockedConfigUnwritable,
    ] {
        assert!(
            seen.contains(method.label()),
            "{} is unreachable under every environment",
            method.label()
        );
    }
}

#[test]
fn a_normal_desktop_keeps_the_browser_flow() {
    // Regression guard for the probe's integration with
    // `auth::browser_suppressed`: a plain desktop must never be downgraded
    // out of the browser flow by the probe. Only DeviceCode and
    // ApiKeyNonInteractive suppress the browser there.
    let desktop = facts(Tri::Yes, Tri::Yes, Tri::Yes, Tri::Yes, Tri::No);
    assert_eq!(
        desktop.preferred_auth_method(),
        AuthMethodChoice::OAuthLoopback
    );

    // And the most pessimistic reading of an inconclusive probe still keeps
    // the browser, because Unknown is optimistic everywhere.
    let inconclusive = facts(
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
        Tri::Unknown,
    );
    assert!(matches!(
        inconclusive.preferred_auth_method(),
        AuthMethodChoice::OAuthLoopback | AuthMethodChoice::OAuthPasteCallback
    ));
}

#[test]
fn probe_is_cheap_and_carries_no_user_data() {
    let (facts, elapsed) = EnvFacts::probe_timed();
    assert!(
        elapsed < Duration::from_millis(500),
        "probe budget exceeded: {elapsed:?}"
    );
    // The serialized form is what telemetry would send. It must contain
    // nothing but the closed Tri vocabulary.
    let json = serde_json::to_string(&facts).expect("facts serialize");
    for value in json
        .split(['{', '}', ',', ':', '"'])
        .filter(|s| !s.is_empty())
    {
        assert!(
            matches!(
                value,
                "tty"
                    | "browser"
                    | "loopback_bind"
                    | "config_writable"
                    | "container"
                    | "proxy"
                    | "yes"
                    | "no"
                    | "unknown"
            ),
            "unexpected token {value:?} in telemetry payload {json}"
        );
    }
}

#[test]
fn loopback_bind_succeeds_on_a_normal_machine() {
    // Sanity check that the probe measures something real rather than
    // always answering the same way.
    assert_eq!(probe_loopback_bind(), Tri::Yes);
}
