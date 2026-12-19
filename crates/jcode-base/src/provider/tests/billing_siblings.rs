// Purpose: Exercise the ordered list of compatible endpoints after an approved sibling also fails.
// Invariants: Offer each remaining sibling once and surface the last failure when no target remains.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/billing_siblings.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
use super::*;

fn write_three_profile_config(a_base: &str, b_base: &str, c_base: &str) {
    let jcode_home = jcode_env::var_os("JCODE_HOME").expect("test JCODE_HOME should be set");
    let profile = |name: &str, base: &str| {
        format!(
            r#"
[providers.{name}]
type = "openai-compatible"
base_url = "{base}"
auth = "none"
model_catalog = false
default_model = "glm-5.3"

[[providers.{name}.models]]
id = "glm-5.3"
"#
        )
    };
    std::fs::write(
        std::path::PathBuf::from(jcode_home).join("config.toml"),
        format!(
            "[provider]\ncross_provider_failover = \"countdown\"\n{}{}{}",
            profile("prof-a", a_base),
            profile("prof-b", b_base),
            profile("prof-c", c_base)
        ),
    )
    .expect("write test config.toml");
    crate::config::invalidate_config_cache();
}

#[test]
fn failing_sibling_offers_the_next_sibling_instead_of_ending_failover() {
    for (status, body) in [
        // The runtime retries 429 and 5xx itself; `Retry-After: 0` keeps
        // those retries instant.
        (
            "429 Too Many Requests\r\nRetry-After: 0",
            r#"{"error":{"message":"rate limited"}}"#,
        ),
        ("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#),
        (
            "500 Internal Server Error\r\nRetry-After: 0",
            r#"{"error":{"message":"boom"}}"#,
        ),
    ] {
        with_clean_provider_test_env(|| {
            let (a_base, _a_hits) = spawn_canned_chat_server(
                "402 Payment Required",
                "application/json",
                BILLING_402_BODY.to_string(),
            );
            let (b_base, b_hits) =
                spawn_canned_chat_server(status, "application/json", body.to_string());
            let (c_base, c_hits) =
                spawn_canned_chat_server("200 OK", "text/event-stream", b_answer_body());
            write_three_profile_config(&a_base, &b_base, &c_base);

            let provider = billing_failover_test_provider();
            provider.set_model("prof-a:glm-5.3").expect("select A");
            let rt = enter_test_runtime();
            let messages = billing_test_messages();
            let run = |provider: &MultiProvider| {
                rt.block_on(async {
                    let stream = provider.complete(&messages, &[], "", None).await?;
                    drain_text(stream).await
                })
            };

            let err = run(&provider).expect_err("A is out of credit");
            let prompt = crate::provider::parse_failover_prompt_message(&err.to_string())
                .expect("prompt for B");
            assert_eq!(prompt.to_provider, "prof-b:glm-5.3");

            provider
                .set_model(&prompt.to_provider)
                .expect("switch to B");
            let err = run(&provider).expect_err("B fails before any output");
            let prompt = crate::provider::parse_failover_prompt_message(&err.to_string())
                .unwrap_or_else(|| {
                    panic!("B answered {status}: expected an offer for prof-c, got: {err:#}")
                });
            assert_eq!(prompt.to_provider, "prof-c:glm-5.3", "{status}");
            assert!(b_hits.load(std::sync::atomic::Ordering::SeqCst) >= 1);
            assert_eq!(c_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
            let notices = provider.drain_startup_notices().join("\n");
            assert!(
                !notices.contains("Switched"),
                "a failing sibling must not be announced as a success: {notices}"
            );

            provider
                .set_model(&prompt.to_provider)
                .expect("switch to C");
            assert_eq!(run(&provider).expect("C answers"), "hello from B");
            assert_eq!(c_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
            for profile in ["prof-a", "prof-b", "prof-c"] {
                crate::provider::models::clear_provider_unavailable_for_account(&format!(
                    "openai-compatible:{profile}"
                ));
            }
        });
    }
}

#[test]
fn every_sibling_failing_surfaces_the_last_error() {
    with_clean_provider_test_env(|| {
        let (a_base, _) = spawn_canned_chat_server(
            "402 Payment Required",
            "application/json",
            BILLING_402_BODY.to_string(),
        );
        let (b_base, _) = spawn_canned_chat_server(
            "401 Unauthorized",
            "application/json",
            r#"{"error":{"message":"bad key on b"}}"#.to_string(),
        );
        write_two_profile_config(&a_base, &b_base, "countdown");
        let provider = billing_failover_test_provider();
        provider.set_model("prof-a:glm-5.3").expect("select A");
        let rt = enter_test_runtime();
        let messages = billing_test_messages();
        let err = rt
            .block_on(async {
                let stream = provider.complete(&messages, &[], "", None).await?;
                drain_text(stream).await
            })
            .expect_err("A is out of credit");
        let prompt =
            crate::provider::parse_failover_prompt_message(&err.to_string()).expect("prompt");
        provider
            .set_model(&prompt.to_provider)
            .expect("switch to B");
        let err = rt
            .block_on(async {
                let stream = provider.complete(&messages, &[], "", None).await?;
                drain_text(stream).await
            })
            .expect_err("B fails and nothing is left");
        let text = format!("{err:#}");
        assert!(crate::provider::parse_failover_prompt_message(&text).is_none());
        assert!(
            text.contains("401") && text.contains("bad key on b"),
            "{text}"
        );
        crate::provider::models::clear_provider_unavailable_for_account("openai-compatible:prof-a");
        crate::provider::models::clear_provider_unavailable_for_account("openai-compatible:prof-b");
    });
}
