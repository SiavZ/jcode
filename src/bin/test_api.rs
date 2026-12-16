use futures::StreamExt;
use jcode::message::{ContentBlock, Message, StreamEvent, ToolDefinition};
use jcode::provider::{EventStream, Provider};
use jcode_provider_anthropic_runtime::AnthropicProvider;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    println!("Testing direct Anthropic provider (Claude OAuth or ANTHROPIC_API_KEY)...");
    let provider = AnthropicProvider::new();

    let messages = vec![Message {
        role: jcode::message::Role::User,
        content: vec![ContentBlock::Text {
            text: "Say hello in exactly 5 words.".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let tools: Vec<ToolDefinition> = vec![];
    let system = "You are a helpful assistant.";

    println!("Sending request...");
    let stream = provider.complete(&messages, &tools, system, None).await?;
    check_stream(stream).await
}

async fn check_stream(mut stream: EventStream) -> anyhow::Result<()> {
    println!("Response:");
    let mut finished = false;
    let mut text = String::new();
    while let Some(event) = stream.next().await {
        let event = event?;
        match &event {
            StreamEvent::Error { message, .. } => anyhow::bail!("{message}"),
            StreamEvent::TextDelta(delta) => text.push_str(delta),
            StreamEvent::TextSuffixReplace { old_text, new_text } => {
                jcode::message::replace_text_suffix(&mut text, old_text, new_text);
            }
            StreamEvent::MessageEnd { .. } => finished = true,
            StreamEvent::RetryRollback { .. } => {
                finished = false;
                text.clear();
            }
            _ => {}
        }
        print!("{event:?} ");
    }
    anyhow::ensure!(finished, "stream closed before message end");
    anyhow::ensure!(!text.trim().is_empty(), "empty assistant response");
    println!("\nDone!");
    Ok(())
}

#[tokio::test]
async fn stream_failures_exit_unsuccessfully() {
    use std::process::{ExitCode, Termination};
    let check = |events| check_stream(Box::pin(futures::stream::iter(events)));
    let text = || Ok(StreamEvent::TextDelta("hello".into()));
    let end = || Ok(StreamEvent::MessageEnd { stop_reason: None });
    assert_eq!(check(vec![text(), end()]).await.report(), ExitCode::SUCCESS);
    for events in [
        vec![text(), end(), Err(anyhow::anyhow!("connection lost"))],
        vec![
            text(),
            Ok(StreamEvent::Error {
                message: "provider failed".into(),
                retry_after_secs: None,
            }),
            end(),
        ],
        vec![
            text(),
            Ok(StreamEvent::RetryRollback { attempt: 1, max: 2 }),
            end(),
        ],
        vec![text()],
    ] {
        assert_eq!(check(events).await.report(), ExitCode::FAILURE);
    }
}
