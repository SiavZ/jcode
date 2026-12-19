// Purpose: Run scripted malformed, valid and mixed tool rounds through both turn loops to test schema correction reminders and the malformed-round bound.
// Invariants: Consecutive malformed rounds end the turn with a stable prefix, valid or mixed rounds reset the bound, and tool examples stay literal.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests/schema_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Mutex;

type ExecLog = Arc<Mutex<Vec<Value>>>;
type SessionLog = Arc<Mutex<Vec<Option<String>>>>;

/// Scripted provider: each `complete` call pops one scripted round from
/// the queue, recording the `resume_session_id` it was handed. Running out
/// of rounds panics, which makes unbounded-loop regressions fail loudly.
#[derive(Clone)]
struct MalformedScriptProvider {
    rounds: Arc<Mutex<Vec<Vec<StreamEvent>>>>,
    session_ids: SessionLog,
}

#[async_trait]
impl Provider for MalformedScriptProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        self.session_ids
            .lock()
            .unwrap()
            .push(resume_session_id.map(str::to_string));
        let mut queue = self.rounds.lock().unwrap();
        let events = queue
            .first()
            .expect("scripted rounds exhausted: turn made an unbounded request")
            .clone();
        queue.remove(0);
        Ok(Box::pin(futures::stream::iter(events.into_iter().map(Ok))))
    }
    fn name(&self) -> &str {
        "malformed-script-test"
    }
    fn model(&self) -> String {
        "glm-test".into()
    }
    fn supports_compaction(&self) -> bool {
        false
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

struct CaptureTool(ExecLog);
#[async_trait]
impl crate::tool::Tool for CaptureTool {
    fn name(&self) -> &str {
        "capture"
    }
    fn description(&self) -> &str {
        "Capture test input"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"value":{"type":"boolean"}},"required":["value"]})
    }
    async fn execute(
        &self,
        input: Value,
        _: crate::tool::ToolContext,
    ) -> Result<crate::tool::ToolOutput> {
        self.0.lock().unwrap().push(input);
        Ok(crate::tool::ToolOutput::new("ok"))
    }
}

/// A round whose single tool call has null arguments: the streamed
/// fragments fail JSON parsing, which is exactly how the reported
/// GLM-5.3 null-argument `write`/`bash` calls reach the agent.
fn malformed_round(id: &str, session: Option<&str>) -> Vec<StreamEvent> {
    let mut events = vec![
        StreamEvent::ToolUseStart {
            id: id.into(),
            name: "capture".into(),
        },
        StreamEvent::ToolInputDeltaFor {
            id: id.into(),
            delta: "{definitely not json".into(),
        },
        StreamEvent::ToolUseEndFor { id: id.into() },
    ];
    if let Some(session) = session {
        events.push(StreamEvent::SessionId(session.into()));
    }
    events.push(StreamEvent::MessageEnd {
        stop_reason: Some("tool_use".into()),
    });
    events
}

fn valid_round(id: &str, value: bool, session: Option<&str>) -> Vec<StreamEvent> {
    let mut events = vec![
        StreamEvent::ToolUseStart {
            id: id.into(),
            name: "capture".into(),
        },
        StreamEvent::ToolInputDeltaFor {
            id: id.into(),
            delta: format!("{{\"value\":{value}}}"),
        },
        StreamEvent::ToolUseEndFor { id: id.into() },
    ];
    if let Some(session) = session {
        events.push(StreamEvent::SessionId(session.into()));
    }
    events.push(StreamEvent::MessageEnd {
        stop_reason: Some("tool_use".into()),
    });
    events
}

/// One malformed plus one valid capture call in a single round.
fn mixed_round(bad_id: &str, good_id: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolUseStart {
            id: bad_id.into(),
            name: "capture".into(),
        },
        StreamEvent::ToolInputDeltaFor {
            id: bad_id.into(),
            delta: "{broken".into(),
        },
        StreamEvent::ToolUseEndFor { id: bad_id.into() },
        StreamEvent::ToolUseStart {
            id: good_id.into(),
            name: "capture".into(),
        },
        StreamEvent::ToolInputDeltaFor {
            id: good_id.into(),
            delta: "{\"value\":true}".into(),
        },
        StreamEvent::ToolUseEndFor { id: good_id.into() },
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".into()),
        },
    ]
}

fn final_text_round() -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta("done".into()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        },
    ]
}

async fn scripted_agent(rounds: Vec<Vec<StreamEvent>>) -> (Agent, SessionLog, ExecLog) {
    let session_ids: SessionLog = Arc::new(Mutex::new(Vec::new()));
    let exec_log: ExecLog = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn Provider> = Arc::new(MalformedScriptProvider {
        rounds: Arc::new(Mutex::new(rounds)),
        session_ids: Arc::clone(&session_ids),
    });
    let registry = Registry::empty();
    registry
        .register(
            "capture".into(),
            Arc::new(CaptureTool(Arc::clone(&exec_log))),
        )
        .await;
    let mut agent = Agent::new(provider, registry);
    agent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "test".into(),
            cache_control: None,
        }],
    );
    (agent, session_ids, exec_log)
}

fn correction_reminders(agent: &Agent) -> Vec<String> {
    agent
        .session
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. }
                if text.starts_with(
                    "<system-reminder>Your previous tool call(s) were rejected as malformed",
                ) =>
            {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

fn null_tool_use_count(agent: &Agent) -> usize {
    agent
        .session
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter(|block| matches!(block, ContentBlock::ToolUse { input, .. } if input.is_null()))
        .count()
}

fn error_tool_result_count(agent: &Agent) -> usize {
    agent
        .session
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter(|block| {
            matches!(
                block,
                ContentBlock::ToolResult {
                    is_error: Some(true),
                    ..
                }
            )
        })
        .count()
}

async fn run_scripted_turn(agent: &mut Agent, streaming: bool) -> Result<()> {
    if streaming {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        agent.run_turn_streaming_mpsc(tx).await
    } else {
        agent.run_turn(false).await.map(|_| ())
    }
}

#[tokio::test]
async fn tool_examples_remain_literal_text_in_both_turn_loops() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let examples = [
        "to=functions.capture {\"value\":true}",
        "Example:\n```text\nto=functions.capture {\"value\":true}\n```\nKeep this suffix.",
        "> to=functions.capture {\"value\":true}\nQuoted example, not an action.",
        "<invoke name=\"capture\"><parameter name=\"value\">true</parameter></invoke>",
        "<｜DSML｜function_calls><｜DSML｜invoke name=\"capture\"><｜DSML｜parameter name=\"value\">true</｜DSML｜parameter></｜DSML｜invoke></｜DSML｜function_calls>",
        "<parameter name=\"value\">true</parameter></invoke></calls>",
        "<invoke name=\"capture\"><parameter name=\"value\">true",
        "Unicode résumé 🔄 before +#+# and to=functions.capture {\"value\":true} after.",
    ];
    for streaming in [false, true] {
        for text in examples {
            // Single-character deltas exercise markers split across chunks.
            let mut round: Vec<_> = text
                .chars()
                .map(|ch| StreamEvent::TextDelta(ch.to_string()))
                .collect();
            round.push(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            });
            let (mut agent, requests, executions) = scripted_agent(vec![round]).await;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            if streaming {
                agent.run_turn_streaming_mpsc(tx).await.unwrap();
            } else {
                assert_eq!(agent.run_turn(false).await.unwrap(), text);
            }
            assert!(executions.lock().unwrap().is_empty(), "{text}");
            assert_eq!(
                requests.lock().unwrap().len(),
                1,
                "no text-based retries: {text}"
            );
            let assistant = agent
                .session
                .messages
                .iter()
                .rfind(|m| m.role == Role::Assistant)
                .unwrap();
            assert!(
                assistant.content.iter().any(
                    |b| matches!(b, ContentBlock::Text { text: stored, .. } if stored == text)
                )
            );
            assert!(
                !assistant
                    .content
                    .iter()
                    .any(|b| matches!(b, ContentBlock::ToolUse { .. }))
            );
            let mut streamed = String::new();
            while let Ok(event) = rx.try_recv() {
                if let ServerEvent::TextDelta { text } = &event {
                    streamed.push_str(text);
                }
                assert!(!matches!(
                    event,
                    ServerEvent::ToolStart { .. }
                        | ServerEvent::ToolExec { .. }
                        | ServerEvent::TextReplace { .. }
                ));
            }
            if streaming {
                assert_eq!(streamed, text);
            }
        }
    }
}

#[tokio::test]
async fn structured_tools_keep_literal_examples_in_arguments() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let input = json!({"value": true, "content": "to=functions.capture {\"value\":false}\n<invoke name=\"capture\"><parameter name=\"value\">false</parameter></invoke>"});
    for streaming in [false, true] {
        let mut round = valid_round("structured", true, None);
        round[1] = StreamEvent::ToolInputDeltaFor {
            id: "structured".into(),
            delta: input.to_string(),
        };
        let (mut agent, requests, executions) =
            scripted_agent(vec![round, final_text_round()]).await;
        run_scripted_turn(&mut agent, streaming).await.unwrap();
        assert_eq!(*executions.lock().unwrap(), vec![input.clone()]);
        assert_eq!(requests.lock().unwrap().len(), 2);
    }
}

mod schema_tests;
#[tokio::test]
async fn consecutive_malformed_rounds_terminate_the_turn_with_stable_prefix() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let (mut agent, session_ids, exec_log) = scripted_agent(vec![
            malformed_round("m1", Some("sess-1")),
            malformed_round("m2", Some("sess-1")),
            malformed_round("m3", Some("sess-1")),
            // A fourth round exists in the script; requesting it would
            // prove the loop is unbounded.
            malformed_round("m4", None),
        ])
        .await;

        let error = run_scripted_turn(&mut agent, streaming)
            .await
            .expect_err("terminal failure once the malformed cap is reached");
        let message = error.to_string();
        assert!(
            message.starts_with("Invalid tool calls:"),
            "stable prefix missing (streaming={streaming}): {message}"
        );
        assert!(message.contains("glm-test"), "got: {message}");
        assert!(message.contains("3 consecutive rounds"), "got: {message}");
        assert!(
            message.contains("arguments must be a JSON object, got null."),
            "got: {message}"
        );
        assert!(message.contains("/model"), "got: {message}");

        // Bounded spend: exactly one request per malformed round, and the
        // fourth scripted round is never requested.
        assert_eq!(
            session_ids.lock().unwrap().len(),
            Agent::MAX_MALFORMED_TOOL_CALL_ROUNDS as usize,
            "streaming={streaming}"
        );
        // The provider session id carried by round 3 is None: it was
        // reset once after the second validation-only round failed.
        assert_eq!(
            *session_ids.lock().unwrap(),
            vec![None, Some("sess-1".into()), None],
            "streaming={streaming}"
        );

        // Null arguments were never executed and never fabricated.
        assert!(exec_log.lock().unwrap().is_empty(), "streaming={streaming}");
        // The invalid tool_use blocks and their error tool results stay
        // in history so the transcript and any resume stay consistent.
        assert_eq!(null_tool_use_count(&agent), 3, "streaming={streaming}");
        assert_eq!(error_tool_result_count(&agent), 3, "streaming={streaming}");
        // Two schema-guided correction attempts were injected before the
        // terminal round.
        let reminders = correction_reminders(&agent);
        assert_eq!(reminders.len(), 2, "streaming={streaming}");
        assert!(reminders[0].contains("capture"), "streaming={streaming}");
        assert!(
            reminders[0].contains("required: value"),
            "streaming={streaming}"
        );
        assert!(
            reminders[0].contains("single JSON object"),
            "streaming={streaming}"
        );
    }
}

#[tokio::test]
async fn valid_tool_calls_reset_the_malformed_round_bound() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let (mut agent, _session_ids, exec_log) = scripted_agent(vec![
            malformed_round("m1", None),
            malformed_round("m2", None),
            valid_round("v1", true, None),
            malformed_round("m3", None),
            malformed_round("m4", None),
            valid_round("v2", false, None),
            final_text_round(),
        ])
        .await;

        run_scripted_turn(&mut agent, streaming)
            .await
            .expect("turn completes: malformed streaks never reach the cap");

        // Only the valid calls executed, with the exact arguments the
        // model sent: nothing null was executed, nothing fabricated.
        assert_eq!(
            *exec_log.lock().unwrap(),
            vec![json!({"value": true}), json!({"value": false})],
            "streaming={streaming}"
        );
        // One correction per validation-only round (two streaks of two).
        assert_eq!(
            correction_reminders(&agent).len(),
            4,
            "streaming={streaming}"
        );
        assert_eq!(null_tool_use_count(&agent), 4, "streaming={streaming}");
        assert_eq!(error_tool_result_count(&agent), 4, "streaming={streaming}");
    }
}

#[tokio::test]
async fn mixed_round_counts_as_progress_and_resets_the_bound() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    // Round 2 is mixed (one malformed + one valid call): it must not
    // count toward the validation-only streak, and its valid call resets
    // the streak. If it counted, rounds 1-4 would hit the cap of 3 and
    // the turn would fail.
    let (mut agent, _session_ids, exec_log) = scripted_agent(vec![
        malformed_round("m1", None),
        mixed_round("bad", "good"),
        malformed_round("m2", None),
        malformed_round("m3", None),
        final_text_round(),
    ])
    .await;

    agent
        .run_turn(false)
        .await
        .expect("mixed rounds must not exhaust the malformed bound");

    // Only the valid call in the mixed round executed.
    assert_eq!(*exec_log.lock().unwrap(), vec![json!({"value": true})]);
    // Corrections were injected after rounds 1, 3, and 4 - none after the
    // mixed round.
    let reminders = correction_reminders(&agent);
    assert_eq!(reminders.len(), 3);
    assert!(reminders[0].contains("capture"));
    // Four malformed calls total (rounds 1, 2, 3, 4) all have their error
    // tool results preserved in history.
    assert_eq!(null_tool_use_count(&agent), 4);
    assert_eq!(error_tool_result_count(&agent), 4);
}
