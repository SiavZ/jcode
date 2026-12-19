// Purpose: Exercise purpose defaults, explicit providers, endpoint validation and browser choice requests.
// Invariants: Missing or malformed credentials cannot trigger cross-provider fallback or leak into errors.
// Outbound module/file tree:
// crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev/transport.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::{tests::*, *};

#[test]
fn voice_routes_independently_to_subscription_or_typesafe_only() {
    let selector = JevPurpose::Voice
        .selector_with(
            |key| {
                assert_eq!(key, VOICE_PROVIDER_ENV);
                Err(std::env::VarError::NotPresent)
            },
            || panic!("voice must ignore memory configuration"),
        )
        .unwrap();
    assert_eq!(selector, "auto");
    assert_eq!(
        JevPurpose::Voice
            .selector_with(
                |key| {
                    assert_eq!(key, VOICE_PROVIDER_ENV);
                    Ok("typesafe".into())
                },
                || panic!()
            )
            .unwrap(),
        "typesafe"
    );
    for (available, expected) in [
        ("JCODE_API_KEY", JevProvider::Jcode),
        ("TYPESAFE_API_KEY", JevProvider::TypeSafe),
    ] {
        let (provider, _) = resolve_voice_with(&selector, |env, _| {
            assert!(matches!(env, "JCODE_API_KEY" | "TYPESAFE_API_KEY"));
            (env == available).then(|| "test-key".into())
        })
        .unwrap();
        assert_eq!(provider, expected);
    }
    assert_eq!(
        resolve_voice_with("auto", |_, _| Some("present".into()))
            .unwrap()
            .0,
        JevProvider::Jcode
    );
    let (provider, _) = resolve_voice_with("typesafe", |env, file| {
        assert_eq!((env, file), ("TYPESAFE_API_KEY", "typesafe.env"));
        Some("typesafe-test-key".into())
    })
    .unwrap();
    assert_eq!(provider, JevProvider::TypeSafe);
    assert_eq!(provider.model(), "jev-latest");
    assert_eq!(
        provider.endpoint("").unwrap(),
        "https://api.typesafe.ai/v1/systemone"
    );
    let (provider, _) = resolve_voice_with("laya", |_, _| None).unwrap();
    assert_eq!(provider, JevProvider::Laya);
    assert_eq!(provider.model(), "laya-latest");
    assert_eq!(
        provider.endpoint("").unwrap(),
        "http://127.0.0.1:8080/v1/systemone"
    );
    for selector in ["auto", "typesafe", "jcode"] {
        let error = resolve_voice_with(selector, |env, _| {
            assert!(matches!(env, "JCODE_API_KEY" | "TYPESAFE_API_KEY"));
            // Other credentials cannot make this route available.
            (env == "OPENROUTER_API_KEY" || env == "AIMLAPI_API_KEY")
                .then(|| "other-account-key".into())
        })
        .unwrap_err();
        assert!(!error.to_string().contains("OPENROUTER_API_KEY"));
        assert!(!error.to_string().contains("AIMLAPI_API_KEY"));
    }
    for selector in ["openrouter", "aimlapi", ""] {
        assert!(
            resolve_voice_with(selector, |_, _| panic!(
                "invalid voice route must not load keys"
            ))
            .is_err()
        );
    }
    assert_eq!(JevPurpose::Voice.capability(), "memory_jev");
}

#[test]
fn purpose_selectors_are_independent_and_browser_defaults_to_subscription_first() {
    let env = |key: &str| match key {
        PROVIDER_ENV => Ok("typesafe".into()),
        BROWSER_PROVIDER_ENV => Ok("openrouter".into()),
        _ => panic!("unexpected configuration lookup"),
    };
    assert_eq!(
        JevPurpose::Memory.selector_with(env, || panic!()).unwrap(),
        "typesafe"
    );
    assert_eq!(
        JevPurpose::Browser.selector_with(env, || panic!()).unwrap(),
        "openrouter"
    );
    let selector = JevPurpose::Browser
        .selector_with(
            |key| {
                assert_eq!(key, BROWSER_PROVIDER_ENV);
                Err(std::env::VarError::NotPresent)
            },
            || panic!("browser must not consult memory config"),
        )
        .unwrap();
    assert_eq!(selector, "auto");
    assert_eq!(
        resolve_with(&selector, |_, _| Some("present".into()))
            .unwrap()
            .0,
        JevProvider::Jcode
    );
    assert_eq!(
        JevPurpose::Memory
            .selector_with(
                |key| {
                    assert_eq!(key, PROVIDER_ENV);
                    Err(std::env::VarError::NotPresent)
                },
                || "aimlapi".into(),
            )
            .unwrap(),
        "aimlapi"
    );
    for purpose in [JevPurpose::Memory, JevPurpose::Browser] {
        assert!(
            purpose
                .selector_with(
                    |_| Err(std::env::VarError::NotUnicode("invalid".into())),
                    || panic!("invalid override must not use defaults"),
                )
                .is_err()
        );
    }
}

#[test]
fn browser_choice_contract_is_distinct_from_memory_noul() {
    let valid = browser_questions();
    for provider in [
        JevProvider::Jcode,
        JevProvider::OpenRouter,
        JevProvider::TypeSafe,
        JevProvider::Aimlapi,
    ] {
        assert!(request_body_for(JevPurpose::Browser, provider, json!("page"), &valid).is_ok());
        assert!(
            request_body_for(JevPurpose::Browser, provider, json!("page"), &questions()).is_err()
        );
        for invalid in [
            json!({}),
            json!({"pick": valid["action"]}),
            json!({"action": valid["action"], "extra": valid["action"]}),
            json!({"action": {"type": "noul", "instructions": "Pick", "criteria": {"a": "A", "b": "B"}}}),
            json!({"action": {"type": "choice", "instructions": {}, "criteria": {"a": "A", "b": "B"}}}),
            json!({"action": {"type": "choice", "instructions": "  ", "criteria": {"a": "A", "b": "B"}}}),
            json!({"action": {"type": "choice", "instructions": "Pick", "criteria": {"a": "A"}}}),
            json!({"action": {"type": "choice", "instructions": "Pick", "criteria": {"a": "A", "b": null}}}),
        ] {
            assert!(
                request_body_for(
                    JevPurpose::Browser,
                    provider,
                    json!("page"),
                    invalid.as_object().unwrap()
                )
                .is_err(),
                "{invalid}"
            );
        }
        for count in [255, 256] {
            let mut q = valid.clone();
            q.get_mut("action").unwrap()["criteria"] = Value::Object(
                (0..count)
                    .map(|i| (i.to_string(), json!("option")))
                    .collect(),
            );
            assert_eq!(
                request_body_for(JevPurpose::Browser, provider, json!("page"), &q).is_ok(),
                count == 255
            );
        }
    }
    assert!(request_body(JevProvider::Jcode, json!("state"), &valid).is_err());
    assert!(request_body(JevProvider::Jcode, json!("state"), &questions()).is_ok());
}

#[test]
fn resolver_keeps_provider_credentials_and_endpoints_isolated() {
    for (selector, expected, key, file, endpoint, model) in [
        (
            "openrouter",
            JevProvider::OpenRouter,
            "OPENROUTER_API_KEY",
            "openrouter.env",
            "https://openrouter.ai/api/alpha/decisions",
            "typesafe/jev-1.13",
        ),
        (
            "typesafe",
            JevProvider::TypeSafe,
            "TYPESAFE_API_KEY",
            "typesafe.env",
            "https://api.typesafe.ai/v1/systemone",
            "jev-latest",
        ),
        (
            "laya",
            JevProvider::Laya,
            "LAYA_API_KEY",
            "laya.env",
            "http://127.0.0.1:8080/v1/systemone",
            "laya-latest",
        ),
        (
            "aimlapi",
            JevProvider::Aimlapi,
            "AIMLAPI_API_KEY",
            "aimlapi.env",
            "https://api.aimlapi.com/v1/decisions",
            "typesafe/jev",
        ),
        (
            "jcode",
            JevProvider::Jcode,
            "JCODE_API_KEY",
            "jcode-subscription.env",
            "https://api.jcode.sh/v1/decisions",
            "typesafe/jev-1.13",
        ),
    ] {
        let (provider, secret) = resolve_with(selector, |env, env_file| {
            assert_eq!((env, env_file), (key, file));
            Some(format!("test-{selector}"))
        })
        .unwrap();
        assert_eq!(provider, expected);
        assert_eq!(secret, format!("test-{selector}"));
        assert_eq!(
            provider
                .endpoint(if provider == JevProvider::Laya {
                    ""
                } else {
                    "https://api.jcode.sh/v1/"
                })
                .unwrap(),
            endpoint
        );
        assert_eq!(provider.model(), model);
    }
    // Laya works without an API key on loopback and normalizes custom base URLs.
    let (provider, secret) = resolve_with("laya", |_, _| None).unwrap();
    assert_eq!(provider, JevProvider::Laya);
    assert!(secret.is_empty());
    assert_eq!(
        JevProvider::Laya.endpoint("http://127.0.0.1:8000").unwrap(),
        "http://127.0.0.1:8000/v1/systemone"
    );
    assert_eq!(
        JevProvider::Laya
            .endpoint("http://localhost:8080/v1")
            .unwrap(),
        "http://localhost:8080/v1/systemone"
    );
    assert_eq!(
        JevProvider::Laya
            .endpoint("http://100.87.178.69:8000")
            .unwrap(),
        "http://100.87.178.69:8000/v1/systemone"
    );
    assert_eq!(
        JevProvider::Laya
            .endpoint("http://node.tailnet.ts.net:8000/v1/decisions")
            .unwrap(),
        "http://node.tailnet.ts.net:8000/v1/systemone"
    );
    for invalid in [
        "http://public.example.com:8080",
        "http://user:secret@127.0.0.1:8080",
        "http://127.0.0.1:8080?token=secret",
        "http://127.0.0.1:8080#frag",
    ] {
        assert!(JevProvider::Laya.endpoint(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn explicit_missing_provider_never_uses_another_key() {
    let mut lookups = Vec::new();
    let error = resolve_with("typesafe", |env, _| {
        lookups.push(env.to_string());
        (env != "TYPESAFE_API_KEY").then(|| "other-provider-secret".into())
    })
    .err()
    .unwrap();
    assert_eq!(lookups, ["TYPESAFE_API_KEY"]);
    assert!(!error.to_string().contains("other-provider-secret"));
    assert!(
        error
            .to_string()
            .contains("TYPESAFE_API_KEY (typesafe.env)")
    );
    assert!(!error.to_string().contains("OPENROUTER_API_KEY"));
}

#[test]
fn auto_prefers_included_subscription_without_shared_slot() {
    for available in [
        "OPENROUTER_API_KEY",
        "TYPESAFE_API_KEY",
        "AIMLAPI_API_KEY",
        "JCODE_API_KEY",
    ] {
        let (provider, _) = resolve_with("auto", |env, _| {
            assert!(!env.starts_with("JCODE_OPENROUTER"));
            (env == available).then(|| "test-secret".into())
        })
        .unwrap();
        assert_eq!(provider.credentials().0, available);
    }
    assert_eq!(
        resolve_with("auto", |_, _| Some("all-present".into()))
            .unwrap()
            .0,
        JevProvider::Jcode
    );
    // Typesafe direct wins over resellers of the same model.
    assert_eq!(
        resolve_with("auto", |env, _| (env != "JCODE_API_KEY")
            .then(|| "k".into()))
        .unwrap()
        .0,
        JevProvider::TypeSafe
    );
    // Deliberate BYOK remains available even when a Jcode login is present.
    assert_eq!(
        resolve_with("openrouter", |_, _| Some("all-present".into()))
            .unwrap()
            .0,
        JevProvider::OpenRouter
    );
    assert!(resolve_with("auto", |_, _| None).is_err());
    assert!(
        resolve_with("untrusted-selector", |_, _| panic!(
            "must not load any credential"
        ))
        .is_err()
    );
    assert!(
        resolve_with("", |_, _| panic!(
            "empty override must not choose another account"
        ))
        .is_err()
    );
}

#[test]
fn empty_and_malformed_credentials_are_rejected_without_echoing() {
    assert!(resolve_with("openrouter", |_, _| Some(" \"\" ".into())).is_err());
    let secret = "sensitive\r\nheader";
    let error = resolve_with("openrouter", |_, _| Some(secret.into()))
        .err()
        .unwrap();
    assert!(!format!("{error:#}").contains("sensitive"));
}

#[test]
fn gateway_requires_secure_trusted_base() {
    for base in [
        "https://api.jcode.sh/v1",
        "https://custom.example/v1/",
        "http://127.0.0.1:4444/v1",
        "http://[::1]:4444/v1",
        "http://localhost/v1",
    ] {
        assert!(trusted_gateway_base(base).is_ok(), "{base}");
    }
    for base in [
        "http://remote.example/v1",
        "https://user:secret@example.com/v1",
        "https://example.com/v1?key=secret",
        "https://example.com/v1#secret",
        "file:///secret",
        "not-a-url",
    ] {
        assert!(trusted_gateway_base(base).is_err());
    }
}
