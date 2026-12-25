// Purpose: Check what a failed model change leaves of the agent's conversation.
// Invariants: The agent has not got the prompt yet, so a refusal keeps the conversation and only a dead agent loses it.
use super::antigravity_tests::synthetic_agent;
use super::*;
use tokio_stream::StreamExt;

async fn answer(provider: &AntigravityProvider, task: &str) -> Result<String> {
    let task = [Message::user(task)];
    let mut stream = provider.complete(&task, &[], "", None).await?;
    let mut answer = String::new();
    while let Some(event) = stream.next().await {
        if let StreamEvent::TextDelta(text) = event? {
            answer.push_str(&text);
        }
    }
    Ok(answer)
}

fn prompts(dir: &std::path::Path) -> Vec<String> {
    let log = std::fs::read_to_string(dir.join("requests")).unwrap();
    log.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|request| request["method"] == "session/prompt")
        .map(|request| request["params"]["prompt"][0]["text"].to_string())
        .collect()
}

fn launches(dir: &std::path::Path) -> usize {
    let log = std::fs::read_to_string(dir.join("launches")).unwrap();
    log.lines().count()
}

/// The server parks this turn and sends it again at the reset. The agent does
/// not advertise loadSession, so only the running one has the conversation.
#[tokio::test]
async fn limit_at_the_model_change_keeps_the_conversation_for_the_parked_turn() {
    for config in [false, true] {
        let (dir, provider) = synthetic_agent(config);
        assert_eq!(answer(&provider, "first").await.unwrap(), "first");
        provider.set_model("future-2099-choice").unwrap();
        std::fs::write(dir.path().join("model-limited"), "").unwrap();
        for _ in 0..2 {
            let limit = answer(&provider, "second").await.unwrap_err();
            assert!(limit.to_string().contains("usage limit reached"), "{limit}");
        }
        assert_eq!(prompts(dir.path()), ["\"first\""]);

        std::fs::remove_file(dir.path().join("model-limited")).unwrap();
        assert_eq!(answer(&provider, "second").await.unwrap(), "second");
        assert_eq!(prompts(dir.path()), ["\"first\"", "\"second\""]);
        assert_eq!(launches(dir.path()), 1);
    }
}

/// An agent that dies at the model change takes the conversation with it. It
/// must not be kept, or every later turn fails on its closed pipe.
#[tokio::test]
async fn agent_that_died_at_the_model_change_is_not_kept() {
    let (dir, provider) = synthetic_agent(false);
    assert_eq!(answer(&provider, "first").await.unwrap(), "first");
    provider.set_model("future-2099-choice").unwrap();
    std::fs::write(dir.path().join("model-crash"), "").unwrap();
    assert!(answer(&provider, "second").await.is_err());
    assert!(provider.agent.lock().await.is_none());
    std::fs::remove_file(dir.path().join("model-crash")).unwrap();
    let lost = answer(&provider, "second").await.unwrap_err();
    assert!(lost.to_string().contains("context was lost"), "{lost}");
    assert_eq!(prompts(dir.path()), ["\"first\""]);

    provider.set_session_id("another-app-session");
    assert_eq!(answer(&provider, "third").await.unwrap(), "third");
}
