// Purpose: Start agy, negotiate ACP capabilities, select models and persist scoped session identifiers.
// Invariants: Check executable, application and canonical directory scope on restore, save before prompting and drop the child on cancellation.
// Outbound module/file tree:
// crates/jcode-provider-antigravity-runtime/src/transport.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/inherited_children.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-antigravity-runtime/src/rpc.rs
// ├── crates/jcode-provider-antigravity/src/catalog.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── external: agy [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-antigravity-runtime/src/transport.rs
// ├── crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// └── crates/jcode-provider-antigravity-runtime/src/lib.rs
use super::rpc::Rpc;
use anyhow::{Context, Result, ensure};
use jcode_message_types::StreamEvent;
use jcode_provider_antigravity::{CatalogModel, CatalogSnapshot};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    process::{Child, ChildStdin, ChildStdout},
    sync::mpsc,
};

pub(super) struct Agent {
    // kill_on_drop applies even when cancellation interrupts a read or handshake.
    _child: Child,
    /// Stops the agent before a daemon reload execs.
    _reload_stop: Option<jcode_base::inherited_children::ReloadStopGuard>,
    rpc: Rpc<ChildStdout, ChildStdin>,
    session: String,
    pub catalog: CatalogSnapshot,
    pub can_restore: bool,
    // ACP agents may omit model selection entirely. Do not invent an empty ID
    // or send a model-switch RPC when using such an agent's default.
    selected: Option<String>,
    model_option: Option<String>,
    legacy_models: bool,
    supports_images: bool,
}
impl Agent {
    pub async fn start(cwd: &std::path::Path) -> Result<Self> {
        Self::start_session(cwd, None).await
    }
    pub async fn start_session(cwd: &std::path::Path, app_session: Option<&str>) -> Result<Self> {
        let path = jcode_base::auth::antigravity::official_cli_path()
            .context(
                "Official Antigravity CLI not found. Install agy or set JCODE_ANTIGRAVITY_CLI",
            )?
            .canonicalize()
            .context("Resolve official Antigravity executable")?;
        let state_dir = if app_session.is_some() {
            Some(jcode_base::storage::jcode_dir()?.join("antigravity-acp-sessions"))
        } else {
            None
        };
        tokio::time::timeout(
            Duration::from_secs(30),
            Self::start_command_session(
                jcode_env::tokio_command(path),
                cwd,
                app_session,
                state_dir.as_deref(),
            ),
        )
        .await
        .context("Antigravity ACP startup timed out")?
    }
    #[cfg(test)]
    pub(super) async fn start_command(
        command: tokio::process::Command,
        cwd: &std::path::Path,
    ) -> Result<Self> {
        Self::start_command_session(command, cwd, None, None).await
    }
    pub(super) async fn start_command_session(
        mut command: tokio::process::Command,
        cwd: &std::path::Path,
        app_session: Option<&str>,
        state_dir: Option<&std::path::Path>,
    ) -> Result<Self> {
        let cwd = cwd
            .canonicalize()
            .context("Resolve Antigravity agent working directory")?;
        ensure!(
            cwd.is_dir(),
            "Antigravity agent working directory is not a directory"
        );
        // Resolve before current_dir changes the subprocess's relative path base.
        let executable = std::path::Path::new(command.as_std().get_program())
            .canonicalize()
            .context("Resolve official Antigravity executable scope")?;
        let mapping = match (app_session, state_dir) {
            (Some(app), Some(dir)) => Some(SessionMapping::new(dir, app, &cwd, &executable)?),
            _ => None,
        };
        let saved = mapping
            .as_ref()
            .map(SessionMapping::read)
            .transpose()?
            .flatten();
        // Own group, so a reload stops the agent's tool subprocesses with it.
        #[cfg(unix)]
        command.process_group(0);
        command
            .arg("acp")
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // A just-written executable can briefly report ETXTBSY ("Text file
        // busy") while a concurrent fork still holds its write descriptor
        // until exec. That window is transient, so retry a few times.
        let mut attempts = 0;
        let mut child = loop {
            match command.spawn() {
                Err(error) if error.raw_os_error() == Some(26) && attempts < 10 => {
                    attempts += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                result => {
                    break result.context(
                        "Start official agy acp. Install Antigravity CLI and sign in with agy acp --login",
                    )?;
                }
            }
        };
        let reload_stop = jcode_base::inherited_children::stop_before_reload(child.id());
        let mut rpc = Rpc::new(
            child.stdout.take().context("ACP stdout missing")?,
            child.stdin.take().context("ACP stdin missing")?,
        );
        let init = rpc.request("initialize", json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"jcode","version":env!("CARGO_PKG_VERSION")}}), None, None).await?;
        ensure!(
            init["protocolVersion"] == 1,
            "Unsupported ACP protocol version"
        );
        let load_session = init["agentCapabilities"]["loadSession"].as_bool() == Some(true);
        let (session, result) = if let Some(session) = saved {
            ensure!(
                load_session,
                "Antigravity ACP has saved conversation context but this agent does not advertise loadSession. Cannot safely resume. Use an agent supporting session/load or start a new Jcode session"
            );
            // session/load re-emits the old transcript as session/update notifications.
            // Drain them for protocol correctness, never forward them as new output.
            let result = rpc.request(
                "session/load",
                json!({"sessionId":session,"cwd":cwd.to_str().context("ACP cwd must be UTF-8")?,"mcpServers":[]}),
                Some(&session),
                None,
            ).await.context("Restore Antigravity ACP conversation with session/load. Existing context was preserved, no new prompt was sent")?;
            (session, result)
        } else {
            let result = rpc
                .request(
                    "session/new",
                    json!({"cwd":cwd.to_str().context("ACP cwd must be UTF-8")?,"mcpServers":[]}),
                    None,
                    None,
                )
                .await?;
            let session = result["sessionId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("ACP session/new omitted sessionId")?
                .to_owned();
            // Must be durable before the first prompt (including cancellation while streaming).
            if let Some(mapping) = &mapping {
                mapping.save(&session)?;
            }
            (session, result)
        };
        let (catalog, model_option) = catalog(&result)?;
        let selected = catalog.default_model_id.clone();
        Ok(Self {
            _child: child,
            _reload_stop: reload_stop,
            rpc,
            session,
            catalog,
            can_restore: load_session && mapping.is_some(),
            selected,
            model_option,
            legacy_models: result["models"].is_object(),
            supports_images: init["agentCapabilities"]["promptCapabilities"]["image"] == true,
        })
    }
    /// Validate locally before sending any session RPC, so a rejected attachment
    /// cannot discard a healthy conversation on agents without session/load.
    pub fn validate_prompt(&self, task: &[Value]) -> Result<()> {
        validate_prompt_capabilities(task, self.supports_images)
    }
    /// Whether the agent can take another request.
    pub fn answered(&self) -> bool {
        self.rpc.answered
    }

    pub async fn prompt(
        &mut self,
        model: &str,
        task: &[Value],
        tx: &mpsc::Sender<Result<StreamEvent>>,
        delivering: impl FnOnce(),
    ) -> Result<()> {
        validate_prompt_capabilities(task, self.supports_images)?;
        let model = if model == "default" {
            self.catalog
                .default_model_id
                .as_deref()
                .or(self.selected.as_deref())
                .unwrap_or("default")
        } else {
            model
        }
        .to_owned();
        if model != "default" && self.selected.as_deref() != Some(model.as_str()) {
            let (method, params) = if let Some(option) = &self.model_option {
                (
                    "session/set_config_option",
                    json!({"sessionId":self.session,"configId":option,"value":model}),
                )
            } else {
                ensure!(
                    self.legacy_models,
                    "This ACP agent did not advertise model switching"
                );
                (
                    "session/set_model",
                    json!({"sessionId":self.session,"modelId":model}),
                )
            };
            // Nobody reads the stream before the prompt goes out.
            self.rpc
                .request(method, params, Some(&self.session), None)
                .await?;
            self.selected = Some(model);
        }
        delivering();
        let result = self
            .rpc
            .request(
                "session/prompt",
                json!({"sessionId":self.session,"prompt":task}),
                Some(&self.session),
                Some(tx),
            )
            .await?;
        let stop = result["stopReason"]
            .as_str()
            .context("ACP prompt omitted stopReason")?;
        // Some ACP agents report optional per-turn counters. Never derive them
        // from usage_update, which measures occupied context instead.
        let usage = &result["usage"];
        let input_tokens = usage["inputTokens"].as_u64();
        let output_tokens = usage["outputTokens"].as_u64();
        if input_tokens.is_some() || output_tokens.is_some() {
            tx.send(Ok(StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens: usage["cachedReadTokens"].as_u64(),
                cache_creation_input_tokens: usage["cachedWriteTokens"].as_u64(),
            }))
            .await
            .context("ACP stream closed")?;
        }
        tx.send(Ok(StreamEvent::MessageEnd {
            stop_reason: Some(stop.into()),
        }))
        .await
        .context("ACP stream closed")?;
        Ok(())
    }
}

pub(super) fn validate_prompt_capabilities(task: &[Value], supports_images: bool) -> Result<()> {
    ensure!(
        supports_images || !task.iter().any(|block| block["type"] == "image"),
        "The official Antigravity runtime did not advertise ACP image input support. Update its CLI or use a text task"
    );
    Ok(())
}

pub(super) fn catalog(result: &Value) -> Result<(CatalogSnapshot, Option<String>)> {
    let mut snapshot = CatalogSnapshot::default();
    let mut option_id = None;
    if let Some(models) = result["models"]["availableModels"].as_array() {
        snapshot.default_model_id = result["models"]["currentModelId"]
            .as_str()
            .map(str::to_owned);
        for model in models {
            let id = model["modelId"]
                .as_str()
                .context("ACP model omitted modelId")?;
            push_model(&mut snapshot, id, model["name"].as_str());
        }
    }
    if let Some(options) = result["configOptions"].as_array() {
        for option in options {
            if option["category"] == "model" || option["id"] == "model" {
                option_id = Some(
                    option["id"]
                        .as_str()
                        .context("ACP model config omitted id")?
                        .into(),
                );
                snapshot.default_model_id = option["currentValue"].as_str().map(str::to_owned);
                fn choices(snapshot: &mut CatalogSnapshot, options: &[Value]) -> Result<()> {
                    for choice in options {
                        if let Some(group) = choice["options"].as_array() {
                            choices(snapshot, group)?;
                        } else {
                            push_model(
                                snapshot,
                                choice["value"]
                                    .as_str()
                                    .context("ACP model choice omitted value")?,
                                choice["name"].as_str(),
                            );
                        }
                    }
                    Ok(())
                }
                choices(
                    &mut snapshot,
                    option["options"]
                        .as_array()
                        .context("ACP model config omitted options")?,
                )?;
            }
        }
    }
    Ok((snapshot, option_id))
}
fn push_model(snapshot: &mut CatalogSnapshot, id: &str, name: Option<&str>) {
    if id.is_empty() || snapshot.models.iter().any(|m| m.id == id) {
        return;
    }
    snapshot.models.push(CatalogModel {
        id: id.into(),
        display_name: name.map(str::to_owned),
        reset_time: None,
        tag_title: None,
        model_provider: None,
        max_tokens: None,
        max_output_tokens: None,
        recommended: false,
        available: true,
        remaining_fraction_milli: None,
    });
}

/// Only public ACP identifiers and their exact scope are persisted, never credentials.
struct SessionMapping {
    path: std::path::PathBuf,
    scope: Value,
}
impl SessionMapping {
    fn new(
        dir: &std::path::Path,
        app: &str,
        cwd: &std::path::Path,
        executable: &std::path::Path,
    ) -> Result<Self> {
        let scope = json!({"appSessionId":app,"cwd":cwd.to_str().context("ACP cwd must be UTF-8")?,"executable":executable.to_str().context("ACP executable must be UTF-8")?});
        // Stable FNV-1a filename, not a security boundary. Verify the full scope on read
        // so even a hash collision fails closed rather than loading another context.
        let mut hash = 0xcbf29ce484222325u64;
        for byte in serde_json::to_vec(&scope)? {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        Ok(Self {
            path: dir.join(format!("{hash:016x}.json")),
            scope,
        })
    }
    fn read(&self) -> Result<Option<String>> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("Read saved Antigravity ACP session mapping"),
        };
        // A malformed mapping must not silently turn into a fresh empty conversation.
        let value: Value = serde_json::from_slice(&bytes).context(
            "Invalid saved Antigravity ACP session mapping. Refusing to discard existing context",
        )?;
        ensure!(
            value["version"] == 1 && value["scope"] == self.scope,
            "Saved Antigravity ACP session scope mismatch. Refusing to load another conversation"
        );
        let session = value["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Saved Antigravity ACP session mapping omitted sessionId")?;
        Ok(Some(session.into()))
    }
    fn save(&self, session: &str) -> Result<()> {
        jcode_base::storage::write_json_secret(
            &self.path,
            &json!({"version":1,"scope":self.scope,"sessionId":session}),
        )
        .context("Persist Antigravity ACP session before sending prompt")
    }
}
