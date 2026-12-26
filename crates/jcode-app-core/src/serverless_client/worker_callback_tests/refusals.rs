// Purpose: Prove that only a gateway worker turn that may have run something ends with an unknown outcome.
// Invariants: Gateway, reverse worker and client are real; only the client's local provider is a fake.
use super::*;
use jcode_provider_core::usage_limit_resume::{usage_limit_hint, with_usage_limit_reset};
use jcode_serverless::{SecretString, TenantId, auth_proxy::TenantGrantSigner};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const LIMIT: &str = "Usage limit reached for this account";
const RESET: Duration = Duration::from_secs(3600);

/// An agent that sends `events` and then hits its limit.
#[derive(Clone)]
struct Limited {
    owns_loop: bool,
    /// Runs its tools itself, unlike a plain model.
    runs_tools: bool,
    /// The limit arrives as a stream event, not as a stream failure.
    reported: bool,
    /// The request itself is refused, so no stream opens.
    refused: bool,
    /// The first request gets this finished answer, and only the next one the
    /// limit.
    answer: Vec<StreamEvent>,
    events: Vec<StreamEvent>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for Limited {
    fn name(&self) -> &str {
        "claude-code"
    }
    fn model(&self) -> String {
        "agent-test".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn handles_tools_internally(&self) -> bool {
        self.runs_tools
    }
    fn owns_agent_loop(&self) -> bool {
        self.owns_loop
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 && !self.answer.is_empty() {
            let answer = self.answer.clone().into_iter().map(Ok);
            return Ok(Box::pin(futures::stream::iter(answer)));
        }
        let limit = with_usage_limit_reset(anyhow::anyhow!(LIMIT), Some(RESET));
        if self.refused {
            return Err(limit);
        }
        let mut events: Vec<_> = self.events.iter().cloned().map(Ok).collect();
        events.push(if self.reported {
            Ok(StreamEvent::Error {
                message: LIMIT.into(),
                retry_after_secs: Some(RESET.as_secs()),
            })
        } else {
            Err(limit)
        });
        Ok(Box::pin(futures::stream::iter(events)))
    }
}

/// Relays to the gateway at `target` as one from before `coordinator` existed:
/// the field gets a name no worker knows, of the same length because HTTP
/// framing counts bytes.
async fn before_coordinator(target: std::net::SocketAddr) -> Result<std::net::SocketAddr> {
    const NAMED: &[u8] = b"\"coordinator\":";
    const UNKNOWN: &[u8] = b"\"unknown_key\":";
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(async move {
                let gateway = TcpStream::connect(target).await?;
                let (mut from_client, mut to_client) = client.into_split();
                let (mut from_gateway, mut to_gateway) = gateway.into_split();
                let up = async {
                    tokio::io::copy(&mut from_client, &mut to_gateway).await?;
                    to_gateway.shutdown().await
                };
                let down = async {
                    let (mut chunk, mut held) = (vec![0; 65536], Vec::new());
                    loop {
                        let n = from_gateway.read(&mut chunk).await?;
                        held.extend_from_slice(&chunk[..n]);
                        while let Some(at) = held.windows(NAMED.len()).position(|w| w == NAMED) {
                            held.splice(at..at + NAMED.len(), UNKNOWN.iter().copied());
                        }
                        // The name may go on in the next chunk.
                        let split = (1..NAMED.len())
                            .rev()
                            .find(|k| held.ends_with(&NAMED[..*k]));
                        let ready = held.len() - split.filter(|_| n > 0).unwrap_or(0);
                        to_client.write_all(&held[..ready]).await?;
                        held.drain(..ready);
                        if n == 0 {
                            return to_client.shutdown().await;
                        }
                    }
                };
                tokio::try_join!(up, down)
            });
        }
    });
    Ok(addr)
}

/// The error the client's agent gets for one gateway turn of `local`.
async fn failure(local: Limited) -> Result<anyhow::Error> {
    failure_at(local, false).await
}

/// `older`: the gateway does not name the turn's own request.
async fn failure_at(local: Limited, older: bool) -> Result<anyhow::Error> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let storage = tempfile::tempdir()?;
    let directory = tempfile::tempdir()?;
    let signer = TenantGrantSigner::new(SecretString::new("refusal-test-signing-key"));
    let tenant = TenantId::remote("refusal-test")?;
    let grant = signer.issue(&tenant, "worker", 600);
    let gateway = crate::serverless_runtime::start_agent_gateway(
        "127.0.0.1:0".parse()?,
        storage.path().to_owned(),
        "http://127.0.0.1:1".into(),
        signer,
        Arc::new(|_, _| anyhow::bail!("unexpected hosted inference")),
    )
    .await?;
    let mut addr = gateway.addr();
    if older {
        addr = before_coordinator(addr).await?;
    }
    let calls = local.calls.clone();
    let requests = 1 + usize::from(!local.answer.is_empty());
    let provider = ServerlessGatewayProvider {
        inference: Some(Arc::new(local)),
        gateway_url: format!("http://{addr}"),
        grant: grant.expose().to_owned(),
        grant_lifecycle: None,
        selection: Mutex::new(exact_route::Selection::new("worker".into())),
        execution: exec_worker::ExecutionWorker::new(directory.path().to_owned()),
        serving: Default::default(),
        interrupts: Default::default(),
    };
    let session = format!("refusal-{}", uuid::Uuid::new_v4());
    provider.set_session_id(&session);
    let error = tokio::time::timeout(Duration::from_secs(180), async {
        let mut stream = provider
            .complete(&[Message::user("deploy")], &[], "", None)
            .await?;
        while let Some(event) = stream.next().await {
            match event {
                Err(error) => return Ok(error),
                Ok(StreamEvent::Error {
                    message,
                    retry_after_secs,
                }) => {
                    return Ok(
                        jcode_agent_runtime::StreamError::new(message, retry_after_secs).into(),
                    );
                }
                Ok(_) => {}
            }
        }
        anyhow::bail!("the turn did not fail")
    })
    .await??;
    drop(provider);
    crate::tool::remote_exec::unregister_session_worker(
        &crate::serverless_runtime::scoped_session_id(&tenant, &session),
    )
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), requests, "{error:#}");
    Ok(error)
}

fn limited(events: Vec<StreamEvent>) -> Limited {
    Limited {
        owns_loop: false,
        runs_tools: true,
        reported: false,
        refused: false,
        answer: vec![],
        events,
        calls: Default::default(),
    }
}

fn tool() -> Vec<StreamEvent> {
    vec![StreamEvent::ToolUseStart {
        id: "t1".into(),
        name: "bash".into(),
    }]
}

#[tokio::test]
async fn limit_before_any_work_keeps_its_reset_and_may_be_sent_again() -> Result<()> {
    let text = || vec![StreamEvent::TextDelta("I will look".into())];
    for local in [
        limited(vec![]),
        limited(text()),
        Limited {
            reported: true,
            ..limited(text())
        },
        Limited {
            refused: true,
            ..limited(vec![])
        },
        Limited {
            refused: true,
            owns_loop: true,
            ..limited(vec![])
        },
    ] {
        let reported = local.reported;
        let error = failure(local).await?;
        let text = format!("{error:#}");
        assert!(text.contains(LIMIT), "{text}");
        assert_eq!(
            crate::network_retry::hosted_turn_stop(&text),
            None,
            "{text}"
        );
        let hint = usage_limit_hint(&error).context("not a usage limit")?;
        let reset = if reported {
            let stream = error.downcast_ref::<jcode_agent_runtime::StreamError>();
            stream.and_then(|error| error.retry_after_secs)
        } else {
            hint.reset_in_secs()
        };
        let reset = reset.context("the reset was lost")?;
        assert!((3500..=3600).contains(&reset), "{reset}");
    }
    Ok(())
}

#[tokio::test]
async fn limit_after_possible_work_stays_unknown() -> Result<()> {
    for local in [
        limited(tool()),
        Limited {
            reported: true,
            ..limited(tool())
        },
        // Antigravity never reports its tools.
        Limited {
            owns_loop: true,
            ..limited(vec![])
        },
    ] {
        let text = format!("{:#}", failure(local).await?);
        assert_eq!(
            crate::network_retry::hosted_turn_stop(&text),
            Some(crate::network_retry::HostedTurnStop::Unknown),
            "{text}"
        );
    }
    Ok(())
}

/// Cut off at its length, so the gateway asks the model once more for the rest.
fn cut_off_answer() -> Limited {
    Limited {
        runs_tools: false,
        answer: vec![
            StreamEvent::TextDelta("I deployed the first".into()),
            StreamEvent::MessageEnd {
                stop_reason: Some("max_tokens".into()),
            },
        ],
        ..limited(vec![])
    }
}

/// A complete answer of the turn is work. A gateway from before `coordinator`
/// does not say which request is the turn's own, so there nothing is proven and
/// what the gateway says about the turn stands.
#[tokio::test]
async fn limit_after_a_finished_answer_is_never_sent_again_at_any_gateway() -> Result<()> {
    for older in [false, true] {
        let text = format!("{:#}", failure_at(cut_off_answer(), older).await?);
        assert!(
            crate::network_retry::hosted_turn_stop(&text).is_some(),
            "older={older}: {text}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn limit_before_any_answer_may_be_sent_again_at_an_older_gateway() -> Result<()> {
    let text = vec![StreamEvent::TextDelta("I will look".into())];
    let error = failure_at(limited(text), true).await?;
    let text = format!("{error:#}");
    assert!(text.contains(LIMIT), "{text}");
    assert_eq!(
        crate::network_retry::hosted_turn_stop(&text),
        None,
        "{text}"
    );
    Ok(())
}
