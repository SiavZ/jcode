// Purpose: Prove a parked turn of an agent that runs its own tools and does not report them is never resent, live or after a restart.
// Invariants: The server driver and the restart are real; only the provider is a fake, sending what the Antigravity runtime sends.
use super::*;

const AGY_503: &str = "Antigravity upstream service unavailable (HTTP 503). The request was not automatically replayed. Check tool progress before resending.";
/// Before the agent got the prompt, so the request fails and no stream opens.
const AGY_NOT_SENT: &str = "ACP session/new failed: usage limit reached, try again in 10 minutes (code -32000). Check agy authentication and configuration";
const AGY_LIMIT: &str = "ACP session/prompt failed: usage limit reached, try again in 10 minutes (code -32000). Check agy authentication and configuration";

/// Sends the given events and then the given failure per request, then answers.
#[derive(Clone)]
struct Scripted {
    name: &'static str,
    owns_loop: bool,
    relays: bool,
    turns: Vec<(Vec<StreamEvent>, &'static str)>,
    calls: Arc<StdMutex<usize>>,
}

#[async_trait]
impl Provider for Scripted {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        let turn = self.turns.get(call - 1);
        if turn.is_some_and(|(_, failure)| *failure == AGY_NOT_SENT) {
            return Err(anyhow!(AGY_NOT_SENT));
        }
        let out: Vec<Result<StreamEvent>> = match self.turns.get(call - 1).cloned() {
            Some((events, failure)) => {
                let events = events.into_iter().map(Ok);
                events.chain([Err(anyhow!(failure))]).collect()
            }
            None => vec![
                Ok(StreamEvent::TextDelta("answered".into())),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ],
        };
        Ok(Box::pin(tokio_stream::iter(out)))
    }

    fn name(&self) -> &str {
        self.name
    }

    fn owns_agent_loop(&self) -> bool {
        self.owns_loop
    }

    fn handles_tools_internally(&self) -> bool {
        self.owns_loop
    }

    fn relays_remote_agent_activity(&self) -> bool {
        self.relays
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// Fail each scripted turn, restart, attach: (requests, terminal lines).
/// An agent that hides its tools never parks once it has the prompt, so half a
/// day passes instead.
fn after_restart(
    name: &'static str,
    (owns_loop, relays): (bool, bool),
    turns: Vec<(Vec<StreamEvent>, &'static str)>,
) -> (usize, Vec<String>) {
    use crate::server::live_turn::{
        LiveTurnInput, idle_live_agent, spawn_tracked_live_turn_with_images,
    };
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (waits, calls) = (turns.len(), Arc::default());
    let parks = !owns_loop || relays || turns.iter().all(|turn| turn.1 == AGY_NOT_SENT);
    let provider = Arc::new(Scripted {
        name,
        owns_loop,
        relays,
        turns,
        calls,
    });
    let id = idle_session();
    let parked_id = id.clone();
    let mut told = daemon(&provider, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        // As a phone message starts a turn.
        let agent = idle_live_agent(&id, &server.sessions, &server.swarm_state.members).await;
        let input = LiveTurnInput {
            message: "deploy the release".into(),
            images: vec![],
            inline_html: false,
            system_reminder: None,
            display_role: None,
            status_detail: None,
            delivery: None,
        };
        let swarm = context(&server);
        let turn = spawn_tracked_live_turn_with_images(&id, agent.unwrap(), input, swarm).await;
        assert!(turn.is_some());
        if !parks {
            return lines(&mut client, DAY / 2).await;
        }
        let told = StdMutex::new(vec![]);
        for _ in 0..waits {
            client
                .until(|event| match event {
                    ServerEvent::Error {
                        message,
                        server_resumes,
                        ..
                    } => {
                        told.lock()
                            .unwrap()
                            .push((message.clone(), *server_resumes));
                        true
                    }
                    _ => false,
                })
                .await;
            if told.lock().unwrap().iter().any(|(_, resumes)| !resumes) {
                break; // Nothing is parked.
            }
        }
        told.into_inner().unwrap()
    });
    told.extend(daemon(&provider, move |server| async move {
        let mut client = Client::connect(&server, &parked_id, &[]).await;
        lines(&mut client, DAY / 2).await
    }));
    let told = told.into_iter().filter(|(_, resumes)| !resumes);
    let told = told.map(|(message, _)| message).collect::<Vec<_>>();
    let calls = *provider.calls.lock().unwrap();
    eprintln!("{name} owns={owns_loop} relays={relays}: {calls} requests, told {told:?}");
    (calls, told)
}

/// What the Antigravity runtime sends for one command it ran.
fn agy_tool() -> Vec<StreamEvent> {
    ["pending", "completed"]
        .map(|status| StreamEvent::StatusDetail {
            detail: format!("Antigravity: git push origin main ({status})"),
        })
        .to_vec()
}

/// One request, one line with the failure, and nothing after a restart.
fn told_once(failure: &str) -> (usize, Vec<String>) {
    (
        1,
        vec![format!("inference already performed work: {failure}")],
    )
}

#[test]
fn b8d4_1a_antigravity_tool_then_503() {
    let seen = after_restart("antigravity", (true, false), vec![(agy_tool(), AGY_503)]);
    assert_eq!(seen, told_once(AGY_503));
}

#[test]
fn b8d4_1b_antigravity_tool_then_usage_limit() {
    let seen = after_restart("antigravity", (true, false), vec![(agy_tool(), AGY_LIMIT)]);
    assert_eq!(seen, told_once(AGY_LIMIT));
}

/// The agent never got the prompt, so the wait may send it.
#[test]
fn limit_before_antigravity_got_the_prompt_waits_and_sends_it_once() {
    let turns = vec![(vec![], AGY_NOT_SENT)];
    assert_eq!(
        after_restart("antigravity", (true, false), turns),
        (2, vec![])
    );
}

/// A generated image is work no transcript holds, so no later request follows.
#[test]
fn b8d4_1c_generated_image_is_never_sent_again() {
    let image = StreamEvent::GeneratedImage {
        id: "i1".into(),
        path: "image.png".into(),
        metadata_path: None,
        output_format: "png".into(),
        revised_prompt: None,
    };
    let text = StreamEvent::TextDelta("draft".into());
    for first in [
        vec![image.clone()],
        vec![image.clone(), text.clone()],
        vec![text, image],
    ] {
        let turns = vec![(first, AGY_503), (vec![], AGY_LIMIT)];
        let seen = after_restart("openai", (false, false), turns);
        assert_eq!(seen, told_once(AGY_503));
    }
}

/// ChatGPT web names sandbox work only in the failure that follows it.
#[test]
fn failure_that_names_earlier_work_is_never_resent() {
    let failure = "inference already performed work: ChatGPT web rejected the request: HTTP 503 Service Unavailable";
    let seen = after_restart("openai", (false, false), vec![(vec![], failure)]);
    assert_eq!(seen, (1, vec![failure.to_string()]));
}

/// The same events from a provider whose tools Jcode runs: no work was done.
#[test]
fn b8d5_status_of_a_plain_provider_is_resent() {
    let seen = after_restart("openai", (false, false), vec![(agy_tool(), AGY_503)]);
    assert_eq!(seen, (2, vec![]));
}

/// A remote agent that relays its tools reported none, so none ran.
#[test]
fn b8d5_harmless_relayed_turn_is_resent() {
    let text = vec![StreamEvent::TextDelta("I will look".into())];
    let seen = after_restart("serverless", (true, true), vec![(text, AGY_503)]);
    assert_eq!(seen, (2, vec![]));
}
