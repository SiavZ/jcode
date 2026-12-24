// Purpose: Run a serialized Temporary Chat and convert the answer into a provider stream.
// Invariants: Check the selected route before accepting an answer. Cancel pending submission before restoring preferences and close the owned page.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/protocol.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/refusal.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/sandbox.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// └── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs

use super::network::*;
use super::page::*;
use super::protocol::{
    build_web_prompt, emit_response, parse_response, with_tool_access_correction,
};
use super::refusal::{claims_no_tool_access, only_announces_action};
use super::sandbox::{sandbox_tools, sandbox_warning, with_sandbox_correction};
use super::*;
use jcode_base::provider::chatgpt_web as web_catalog;
use jcode_provider_core::EventStream;
use std::sync::Arc;
use tokio_stream::wrappers::ReceiverStream;

impl ChatGptWebState {
    pub(crate) fn new() -> Self {
        Self {
            turn_lock: Mutex::new(()),
        }
    }

    pub(crate) async fn complete(
        self: Arc<Self>,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        model: &str,
        effort: Option<&str>,
    ) -> Result<EventStream> {
        let prompt = build_web_prompt(messages, tools, system)?;
        // Sessions saved with a pre-discovery fixed ID keep their model and Power.
        let (model, effort) = match web_catalog::legacy_web_alias(model) {
            Some((family, power)) => (family.to_string(), Some(power.to_string())),
            None => (model.to_string(), effort.map(str::to_string)),
        };
        let advertised_tools: Vec<String> = tools.iter().map(|tool| tool.name.clone()).collect();
        let (tx, rx) = mpsc::channel(128);

        tokio::spawn(async move {
            if tx
                .send(Ok(StreamEvent::ConnectionType {
                    connection: "browser/chatgpt-web".to_string(),
                }))
                .await
                .is_err()
            {
                return;
            }
            if tx
                .send(Ok(StreamEvent::StatusDetail {
                    detail: format!("Using {model} through your logged-in ChatGPT web session"),
                }))
                .await
                .is_err()
            {
                return;
            }

            let mut prompt = prompt;
            let mut corrected = false;
            let sandbox_ran = AtomicBool::new(false);
            let mut refusal_corrected = false;
            // With `bash` on offer, a ChatGPT sandbox shell call is run on
            // this computer instead, so the turn can stop at that call.
            let redirect = advertised_tools.iter().any(|tool| tool == "bash");
            loop {
                let mut answer = match self
                    .run_turn(
                        &prompt,
                        &model,
                        effort.as_deref(),
                        redirect,
                        &sandbox_ran,
                        &tx,
                    )
                    .await
                {
                    Ok(answer) => answer,
                    Err(err) => {
                        let err = sandbox::sandbox_failure(err, &sandbox_ran);
                        send_best_effort(&tx, Err(err)).await;
                        return;
                    }
                };
                // The redirected answer requests a jcode tool, so the sandbox
                // and refusal checks below let it through unchanged.
                if let Some(redirected) = answer
                    .sandbox_call
                    .as_ref()
                    .filter(|_| redirect)
                    .and_then(sandbox::redirected_response)
                {
                    jcode_base::logging::warn(
                        "ChatGPT web used its own sandbox shell; running that command on this computer instead",
                    );
                    let detail = format!(
                        "{model} tried ChatGPT's remote sandbox. Running the command on this computer instead"
                    );
                    if tx
                        .send(Ok(StreamEvent::StatusDetail { detail }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    answer.text = redirected;
                }
                let sandbox = sandbox_tools(&answer.builtin);
                // An answer that requests jcode tools is acted on locally, so
                // only a final answer computed in the sandbox is suspect.
                let requests_jcode_tools = parse_response(&answer.text)
                    .map(|parsed| !parsed.calls.is_empty())
                    .unwrap_or(true);
                let mut text = answer.text;
                if !sandbox.is_empty() && !requests_jcode_tools {
                    jcode_base::logging::warn(&format!(
                        "ChatGPT web answered from its own sandbox ({}) instead of jcode tools",
                        sandbox.join(", ")
                    ));
                    if !corrected {
                        corrected = true;
                        send_best_effort(&tx, Ok(StreamEvent::StatusDetail {
                                detail: format!(
                                    "{model} used ChatGPT's remote sandbox instead of this computer. Retrying with a correction"
                                ),
                            })).await;
                        prompt = with_sandbox_correction(&prompt, &sandbox);
                        continue;
                    }
                    text = format!("{}\n\n{text}", sandbox_warning(&sandbox));
                } else if !requests_jcode_tools
                    && !advertised_tools.is_empty()
                    && !refusal_corrected
                    && (claims_no_tool_access(&text) || only_announces_action(&text))
                {
                    // ChatGPT's own "I can't access your computer" prior
                    // sometimes wins over the protocol, often after earlier
                    // malformed calls were rejected. It may also stop right
                    // after "I'll check the machine." Re-ask once.
                    refusal_corrected = true;
                    jcode_base::logging::warn(
                        "ChatGPT web called no jcode tools (claimed no access or only announced an action); retrying with a correction",
                    );
                    send_best_effort(&tx, Ok(StreamEvent::StatusDetail {
                            detail: format!(
                                "{model} claimed it cannot use jcode tools. Retrying with a correction"
                            ),
                        })).await;
                    prompt = with_tool_access_correction(&prompt);
                    continue;
                }
                if let Err(err) = emit_response(&tx, &text, &advertised_tools).await {
                    send_best_effort(&tx, Err(err)).await;
                }
                return;
            }
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    async fn run_turn(
        &self,
        prompt: &str,
        model: &str,
        effort: Option<&str>,
        redirect_sandbox: bool,
        sandbox_ran: &AtomicBool,
        tx: &mpsc::Sender<Result<StreamEvent>>,
    ) -> Result<WebAnswer> {
        if !crate::is_chatgpt_web_model(model) {
            anyhow::bail!("Unsupported ChatGPT web model: {model}");
        }
        if tx.is_closed() {
            anyhow::bail!("ChatGPT web response consumer was closed before browser setup");
        }
        if !web_catalog::find_model(model).is_some_and(|model| model.available) {
            // The user asked for a web model, so a signed-out profile may show
            // the one-time sign-in window here.
            web_catalog::refresh_models_with(web_instance::SignIn::Interactive)
                .await
                .context("Failed to refresh the connected account's ChatGPT web models")?;
        }
        let selected = web_catalog::find_model(model).filter(|model| model.available)
            .ok_or_else(|| anyhow::anyhow!("ChatGPT web model '{model}' was not observed as selectable in this browser account. Refresh /model and choose an available [web] route"))?;
        let _turn_guard = self.turn_lock.lock().await;
        let _session_guard = web_catalog::lock_session().await;
        if tx.is_closed() {
            anyhow::bail!("ChatGPT web response consumer was closed before creating its owned tab");
        }
        send_phase(tx, jcode_message_types::ConnectionPhase::Authenticating).await?;
        // The turn runs in jcode's private, invisible browser. A visible
        // window appears only if ChatGPT needs the user to sign in.
        let (instance, page) =
            web_instance::open_signed_in_page(web_instance::SignIn::Interactive).await?;
        let browser = Tab {
            instance: &instance,
            page: &page,
            sandbox_ran,
        };
        let mut original = None;
        let mut submission_started = false;
        let mut restoration_allowed = true;
        let mut early_cleanup_error = None;
        let cancel_key = format!("{}-submit", next_owned_tab_name());
        let result = async {
            // Catalog routes name the exact ChatGPT model and thinking level in
            // the request body; the picker (which shows only part of the
            // catalog) is not touched. Picker-only routes use the old path.
            let route = network_path_enabled()
                .then(|| web_catalog::request_route(model, effort))
                .flatten();
            if let Some((slug, thinking)) = route.clone() {
                browser.ui(json!({"op":"ready"})).await?;
                let stream_key = format!("{cancel_key}-stream");
                let route_json = json!({"slug": slug, "effort": thinking});
                arm_network_send_route(&browser, &stream_key, prompt, Some(&route_json)).await?;
                let composer_text = placeholder_for(&stream_key);
                insert_prompt(&browser, &composer_text).await?;
                arm_network_send_route(&browser, &stream_key, prompt, Some(&route_json)).await
                    .context("ChatGPT network hook could not be re-armed before Send")?;
                if tx.is_closed() { anyhow::bail!("ChatGPT web response consumer was closed before submission"); }
                send_phase(tx, jcode_message_types::ConnectionPhase::SendingRequest).await?;
                let (length, hash) = utf16_fingerprint(&composer_text);
                submission_started = true;
                let submission = browser.ui(json!({"op":"submit", "route": route_json, "length":length, "hash":hash, "cancelKey":cancel_key, "armedKey": stream_key}));
                tokio::pin!(submission);
                tokio::select! {
                    biased;
                    _ = tx.closed() => {
                        if let Err(error) = cancel_submission(&browser, &cancel_key).await {
                            restoration_allowed = false;
                            return Err(error.context("Pending submission could not be cancelled, so its owned tab was closed"));
                        }
                        drop(submission.await);
                        anyhow::bail!("ChatGPT web response consumer was closed before submission");
                    },
                    response = &mut submission => { response.context("Failed to submit the temporary ChatGPT prompt")?; }
                }
                send_phase(tx, jcode_message_types::ConnectionPhase::WaitingForResponse).await?;
                let answer = poll_network_stream(&browser, &selected, None, &stream_key, prompt, redirect_sandbox, tx).await?;
                verify_served(&answer, &slug, thinking.as_deref())?;
                jcode_base::logging::info(&format!(
                    "ChatGPT web turn served model={} thinking_effort={} (requested route {} effort {})",
                    answer.served.as_deref().unwrap_or("unknown"),
                    answer.served_effort.as_deref().unwrap_or("none"),
                    model,
                    effort.unwrap_or("default"),
                ));
                return Ok(answer);
            }
            let selection = browser.ui(json!({"op":"prepare", "label":selected.label, "effort":effort})).await?;
            original = selection.get("original").cloned();
            let effective_effort = selection.get("effort").and_then(Value::as_str)
                .filter(|value| !value.is_empty()).ok_or_else(|| anyhow::anyhow!("ChatGPT did not return a verified thinking effort"))?;
            if !page_verification_ready(&selection, &selected.label, effective_effort) {
                anyhow::bail!("ChatGPT did not verify the exact model, effort, and Temporary Chat before prompt insertion");
            }
            // Network path: the composer gets a short placeholder and the page
            // sends it with its own sentinel headers. An in-page hook swaps the
            // exact prompt into that request and streams the raw answer back.
            // Any failure before Send falls back to pasting the full prompt.
            let stream_key = format!("{cancel_key}-stream");
            let network = network_path_enabled()
                && arm_network_send(&browser, &stream_key, prompt).await.is_ok();
            let composer_text = if network { placeholder_for(&stream_key) } else { prompt.to_string() };
            insert_prompt(&browser, &composer_text).await?;
            // Arming happens before the composer reflows, so re-check that
            // the hook is still in place right before Send.
            if network {
                arm_network_send(&browser, &stream_key, prompt).await
                    .context("ChatGPT network hook could not be re-armed before Send")?;
            }
            if tx.is_closed() { anyhow::bail!("ChatGPT web response consumer was closed before submission"); }
            send_phase(tx, jcode_message_types::ConnectionPhase::SendingRequest).await?;
            let (length, hash) = utf16_fingerprint(&composer_text);
            submission_started = true;
            let armed_key = network.then_some(stream_key.as_str());
            let submission = browser.ui(json!({"op":"submit", "label":selected.label, "effort":effective_effort, "length":length, "hash":hash,"cancelKey":cancel_key, "armedKey": armed_key}));
            tokio::pin!(submission);
            tokio::select! {
                biased;
                _ = tx.closed() => {
                    // Dropping a future does not stop JavaScript already running.
                    // Await a successfully cancelled evaluation before restoration.
                    if let Err(error) = cancel_submission(&browser, &cancel_key).await {
                        restoration_allowed = false;
                        return Err(error.context("Pending submission could not be cancelled, so its owned tab was closed before any preference restoration"));
                    }
                    drop(submission.await);
                    anyhow::bail!("ChatGPT web response consumer was closed before submission");
                },
                response = &mut submission => { response.context("Failed to verify and submit the temporary ChatGPT prompt")?; }
            }
            send_phase(tx, jcode_message_types::ConnectionPhase::WaitingForResponse).await?;
            if network {
                poll_network_stream(&browser, &selected, Some(effective_effort), &stream_key, prompt, redirect_sandbox, tx).await
            } else {
                poll_for_response(&browser, &selected, effective_effort, tx).await
            }
        }.await;
        if let Err(error) = &result {
            debug_dump(&browser, prompt, error).await;
        }
        // A page that stopped answering DevTools cannot run the cancel, stop
        // or restore steps either; each would wait out its own timeout.
        // Closing the owned tab ends its generation.
        let unresponsive = result.as_ref().err().is_some_and(page_unresponsive);
        if unresponsive {
            restoration_allowed = false;
        }
        // Every post-submit failure must quiesce generation before changing
        // account-wide preferences.
        if result.is_err() && submission_started && restoration_allowed {
            let quiescence = async {
                cancel_submission(&browser, &cancel_key).await?;
                let stopped = browser.ui(json!({"op":"stop"})).await?;
                anyhow::ensure!(
                    stopped.get("busy").and_then(Value::as_bool) == Some(false),
                    "ChatGPT did not acknowledge idle generation"
                );
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = quiescence {
                restoration_allowed = false;
                early_cleanup_error = Some(error.context("Could not confirm submission and generation stopped before closing the owned tab"));
            }
        }
        let restoration = match original {
            Some(original) if restoration_allowed => browser
                .ui(json!({"op":"restore", "original":original}))
                .await
                .map(|_| ()),
            Some(_) if unresponsive => Err(anyhow::anyhow!(
                "the ChatGPT model picker could not be restored because the page stopped responding"
            )),
            Some(_) => Err(anyhow::anyhow!(
                "Original preferences were not restored because pending browser execution could not be safely quiesced"
            )),
            None => Ok(()),
        };
        let close = instance
            .close_page(&page)
            .await
            .context("Failed to close the owned ChatGPT tab");
        let close = match (close, early_cleanup_error) {
            (Ok(()), Some(error)) => Err(error),
            (Err(error), Some(earlier)) => {
                Err(error.context(format!("Earlier browser cleanup failed: {earlier:#}")))
            }
            (result, None) => result,
        };
        let cleanup = match (restoration, close) {
            (Ok(()), result) => result,
            (Err(error), Ok(())) => Err(error.context("The owned ChatGPT tab was closed, but original model/effort preferences could not be restored")),
            (Err(error), Err(close_error)) => Err(error.context(format!("Browser cleanup also failed: {close_error:#}"))),
        };
        match (result, cleanup) {
            (Ok(response), Ok(())) => Ok(response),
            (Err(error), Ok(())) => Err(explain_turn_error(error, prompt.len())),
            (Ok(_), Err(error)) => Err(error.context(
                "ChatGPT answered, but its owned browser state could not be cleaned up safely",
            )),
            // Lead with the cause; cleanup trouble is secondary detail.
            (Err(error), Err(cleanup_error)) => Err(anyhow::anyhow!(
                "{:#} (browser cleanup also failed: {cleanup_error:#})",
                explain_turn_error(error, prompt.len())
            )),
        }
    }
}
