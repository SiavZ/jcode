// Purpose: Start an enabled language server for one workspace query and exchange framed JSON-RPC messages.
// Invariants: Confine input to the workspace, bound frames and waits, retain diagnostics for the open URI and shut down the child.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/lsp.rs
// ├── crates/jcode-app-core/src/tool/lsp/config.rs
// ├── crates/jcode-app-core/src/tool/lsp_fixture.py
// ├── crates/jcode-app-core/src/tool/lsp_special_file_tests.rs
// ├── crates/jcode-app-core/src/tool/lsp_test_fixture.rs
// ├── crates/jcode-app-core/src/tool/lsp_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: plugin language server [runtime]
// ├── external: python3 [test]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// ├── external: tokio [runtime]
// └── external: url [runtime]
//! Enabled-plugin language servers. Each invocation owns its process, so plugin
//! disablement, workspace changes and cancelled calls cannot leak a shared server.
use super::{Tool, ToolContext, ToolOutput};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    time::timeout,
};

mod config;
use config::*;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(test)]
#[path = "lsp_special_file_tests.rs"]
mod special_file_tests;

pub struct LspTool;
impl LspTool {
    pub fn new() -> Self {
        Self
    }
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u64,
    diagnostic_uri: Option<String>,
    diagnostics: BTreeMap<String, Value>,
    settings: Value,
}
impl Client {
    fn spawn(server: &PluginServer, workspace: &Path) -> Result<Self> {
        let mut command = jcode_env::tokio_command(&server.config.command);
        // Relative executable paths are rooted at the plugin, bare commands use PATH.
        if Path::new(&server.config.command).components().count() > 1
            && !Path::new(&server.config.command).is_absolute()
        {
            command = jcode_env::tokio_command(server.root.join(&server.config.command));
        }
        let data = server
            .plugin
            .as_ref()
            .map(jcode_base::plugin::prepare_data_dir)
            .transpose()?;
        let mut child = command
            .args(&server.config.args)
            .envs(&server.config.env)
            .env("CLAUDE_PLUGIN_ROOT", &server.root)
            .env("JCODE_PLUGIN_ROOT", &server.root)
            .envs(data.as_ref().map(|data| ("CLAUDE_PLUGIN_DATA", data)))
            .current_dir(workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Start plugin LSP {}", server.name))?;
        let input = child.stdin.take().context("Missing LSP stdin")?;
        let output = BufReader::new(child.stdout.take().context("Missing LSP stdout")?);
        Ok(Self {
            child,
            input,
            output,
            id: 0,
            diagnostic_uri: None,
            diagnostics: BTreeMap::new(),
            settings: server.config.settings.clone().unwrap_or(Value::Null),
        })
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        let body = serde_json::to_vec(&value)?;
        ensure!(body.len() <= MAX_MESSAGE, "LSP outgoing message too large");
        timeout(REQUEST_TIMEOUT, async {
            self.input
                .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
                .await?;
            self.input.write_all(&body).await?;
            self.input.flush().await?;
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("LSP write timed out")?
    }
    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        if method == "textDocument/didOpen" {
            self.diagnostic_uri = params
                .pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .map(str::to_owned);
            self.diagnostics.clear();
        }
        self.send(json!({"jsonrpc":"2.0", "method":method, "params":params}))
            .await
    }
    async fn read(&mut self) -> Result<Value> {
        let mut length = None;
        let mut total = 0;
        loop {
            let mut line = String::new();
            let count = (&mut self.output).take(8193).read_line(&mut line).await?;
            ensure!(count > 0, "LSP server closed stdout");
            total += count;
            ensure!(total <= 8192, "LSP headers too large");
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("Content-Length")
            {
                length = Some(value.trim().parse::<usize>()?);
            }
        }
        let length = length.context("LSP response missing Content-Length")?;
        ensure!(length <= MAX_MESSAGE, "LSP response too large");
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).await?;
        Ok(serde_json::from_slice(&body)?)
    }
    async fn handle(&mut self, message: &Value) -> Result<()> {
        if message.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
            && let Some(uri) = message.pointer("/params/uri").and_then(Value::as_str)
            && self.diagnostic_uri.as_deref() == Some(uri)
        {
            self.diagnostics.insert(
                uri.into(),
                message
                    .pointer("/params/diagnostics")
                    .cloned()
                    .unwrap_or(json!([])),
            );
        }
        if let (Some(id), Some(method)) = (
            message.get("id"),
            message.get("method").and_then(Value::as_str),
        ) {
            let response = match method {
                "workspace/configuration" => {
                    let items = message.pointer("/params/items").and_then(Value::as_array);
                    let result: Vec<Value> = items
                        .into_iter()
                        .flatten()
                        .map(|item| match item.get("section").and_then(Value::as_str) {
                            Some(section) => section
                                .split('.')
                                .try_fold(&self.settings, |v, key| v.get(key))
                                .cloned()
                                .unwrap_or(Value::Null),
                            None => self.settings.clone(),
                        })
                        .collect();
                    json!({"jsonrpc":"2.0", "id":id, "result":result})
                }
                "client/registerCapability"
                | "client/unregisterCapability"
                | "window/workDoneProgress/create" => {
                    json!({"jsonrpc":"2.0", "id":id, "result":null})
                }
                _ => {
                    json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601,"message":"Client method not supported"}})
                }
            };
            self.send(response).await?;
        }
        Ok(())
    }
    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let id = self.id;
        timeout(REQUEST_TIMEOUT, async {
            self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .await?;
            loop {
                let message = self.read().await?;
                if message.get("id").and_then(Value::as_u64) == Some(id)
                    && message.get("method").is_none()
                {
                    if let Some(error) = message.get("error") {
                        bail!("LSP {method}: {error}");
                    }
                    return Ok(message.get("result").cloned().unwrap_or(Value::Null));
                }
                self.handle(&message).await?;
            }
        })
        .await
        .with_context(|| format!("LSP {method} timed out"))?
    }
    async fn shutdown(&mut self) {
        let _ = timeout(
            Duration::from_secs(2),
            self.request("shutdown", Value::Null),
        )
        .await;
        let _ = timeout(Duration::from_secs(1), self.notify("exit", Value::Null)).await;
        if timeout(Duration::from_secs(1), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

#[cfg(test)]
#[path = "lsp_test_fixture.rs"]
mod test_fixture;
#[cfg(test)]
use test_fixture::{Restore, fixture_plugin};

#[cfg(test)]
#[path = "lsp_tests.rs"]
mod tests;

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn invalid_sibling_server_does_not_block_matching_plugin_server() {
        for broken in [
            json!({"command":"${JCODE_LSP_TEST_MISSING_SIBLING_994315}","extensionToLanguage":{".py":"python"}}),
            json!({"command":42,"extensionToLanguage":{".py":"python"}}),
        ] {
            let dir = fixture_plugin(json!({"lspServers":{
                "broken":broken,
                "rust":{"command":"must-not-start-rust-fixture","extensionToLanguage":{".rs":"rust"}}
            }}));
            let root = dir.path().canonicalize().unwrap();
            let plugin = jcode_base::plugin::PluginRoot {
                name: "same".into(),
                marketplace: "market".into(),
                root: root.clone(),
                version: None,
                scope: jcode_base::plugin::PluginScope::User,
            };
            for selected in [None, Some("market/same:rust")] {
                let server =
                    matching_plugin_server(&root, ".rs", selected, [plugin.clone()]).unwrap();
                assert_eq!(server.name, "market/same:rust");
            }
            assert!(
                matching_plugin_server(&root, ".py", Some("market/same:broken"), [plugin]).is_err()
            );
        }
    }

    #[tokio::test]
    async fn transport_retains_only_opened_document_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let config: ServerConfig = serde_json::from_value(json!({
            "command":"python3","args":["-u","-c",include_str!("lsp_fixture.py")],
            "env":{"FIXTURE_DIAGNOSTIC_FLOOD":"1"},"extensionToLanguage":{".rs":"rust"}
        }))
        .unwrap();
        let server = PluginServer {
            name: "fixture/diagnostics:server".into(),
            root: dir.path().into(),
            config,
            plugin: None,
        };
        let mut client = Client::spawn(&server, dir.path()).unwrap();
        client.request("initialize", json!({})).await.unwrap();
        client.notify("initialized", json!({})).await.unwrap();
        for uri in ["file:///first.rs", "file:///second.rs"] {
            client
                .notify("textDocument/didOpen", json!({"textDocument":{"uri":uri}}))
                .await
                .unwrap();
            client
                .request("textDocument/hover", json!({"textDocument":{"uri":uri}}))
                .await
                .unwrap();
            assert_eq!(
                client
                    .diagnostics
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                vec![uri]
            );
            assert_eq!(client.diagnostics[uri][0]["message"], "fixture diagnostic");
        }
        client.shutdown().await;
    }
}

#[derive(Deserialize)]
struct Input {
    operation: String,
    file_path: String,
    #[serde(default)]
    line: Option<u64>,
    #[serde(default)]
    character: Option<u64>,
    #[serde(default)]
    server: Option<String>,
}

#[async_trait]
impl Tool for LspTool {
    fn name(&self) -> &str {
        "lsp"
    }
    fn description(&self) -> &str {
        "Query enabled plugin language servers."
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{
            "intent":super::intent_schema_property(),
            "operation":{"type":"string","enum":["hover","definition","references","documentSymbols","diagnostics"]},
            "file_path":{"type":"string"},"line":{"type":"integer","minimum":1,"description":"1-based line."},"character":{"type":"integer","minimum":1,"description":"1-based UTF-16 column."},
            "server":{"type":"string","description":"Exact marketplace/plugin:server name, required if multiple servers match."}
        },"required":["operation","file_path"]})
    }
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let input: Input = serde_json::from_value(input)?;
        ensure!(
            [
                "hover",
                "definition",
                "references",
                "documentSymbols",
                "diagnostics"
            ]
            .contains(&input.operation.as_str()),
            "Unsupported LSP operation"
        );
        let workspace = ctx.resolve_path(Path::new(".")).canonicalize()?;
        let file = ctx
            .resolve_path(Path::new(&input.file_path))
            .canonicalize()?;
        ensure!(
            file.starts_with(&workspace),
            "LSP file must be inside the current workspace"
        );
        let extension = format!(
            ".{}",
            file.extension()
                .and_then(|s| s.to_str())
                .context("File has no extension")?
        );
        let plugins = jcode_base::plugin::enabled_plugins_for_dir(&workspace);
        let server =
            matching_plugin_server(&workspace, &extension, input.server.as_deref(), plugins)?;
        run_server(&server, &workspace, &file, &extension, &input).await
    }
}

async fn run_server(
    server: &PluginServer,
    workspace: &Path,
    file: &Path,
    extension: &str,
    input: &Input,
) -> Result<ToolOutput> {
    let mut content = String::new();
    tokio::fs::File::from_std(open_regular_file(file)?)
        .take((MAX_MESSAGE / 2 + 1) as u64)
        .read_to_string(&mut content)
        .await?;
    ensure!(content.len() <= MAX_MESSAGE / 2, "LSP file too large");
    let uri = url::Url::from_file_path(file)
        .map_err(|_| anyhow::anyhow!("Invalid file URI"))?
        .to_string();
    let root_uri = url::Url::from_directory_path(workspace)
        .map_err(|_| anyhow::anyhow!("Invalid workspace URI"))?
        .to_string();
    let mut client = Client::spawn(server, workspace)?;
    let result: Result<Value> = async {
            let initialized = client.request("initialize", json!({"processId":std::process::id(),"rootUri":root_uri,
                "capabilities":{"workspace":{"configuration":true},"textDocument":{"publishDiagnostics":{},"diagnostic":{},"hover":{"contentFormat":["plaintext","markdown"]}}},
                "initializationOptions":server.config.initialization_options,
                "workspaceFolders":[{"uri":root_uri,"name":workspace.file_name().and_then(|s| s.to_str()).unwrap_or("workspace")}]
            })).await?;
            client.notify("initialized", json!({})).await?;
            if let Some(settings) = &server.config.settings { client.notify("workspace/didChangeConfiguration", json!({"settings":settings})).await?; }
            client.notify("textDocument/didOpen", json!({"textDocument":{"uri":uri,"languageId":server.config.extension_to_language[extension],"version":1,"text":content}})).await?;
            let document = json!({"uri":uri});
            let position = json!({"line":input.line.unwrap_or(1).checked_sub(1).context("line must be >= 1")?,"character":input.character.unwrap_or(1).checked_sub(1).context("character must be >= 1")?});
            let result = match input.operation.as_str() {
                "documentSymbols" => client.request("textDocument/documentSymbol", json!({"textDocument":document})).await?,
                "diagnostics" => {
                    if initialized.pointer("/capabilities/diagnosticProvider").is_some_and(|v| !v.is_null() && v != &Value::Bool(false)) {
                        client.request("textDocument/diagnostic", json!({"textDocument":document})).await?
                    } else {
                        let published = timeout(Duration::from_secs(5), async {
                            loop {
                                if let Some(diagnostics) = client.diagnostics.get(&uri) { return Ok::<_,anyhow::Error>(diagnostics.clone()); }
                                let message = client.read().await?;
                                client.handle(&message).await?;
                            }
                        }).await.context("No diagnostics published within 5 seconds; this does not mean the file is error-free")??;
                        json!({"kind":"full","items":published})
                    }
                }
                operation => {
                    let mut params = json!({"textDocument":document,"position":position});
                    if operation == "references" { params["context"] = json!({"includeDeclaration":true}); }
                    client.request(&format!("textDocument/{operation}"), params).await?
                }
            };
            Ok(json!({"server":server.name,"file":uri,"operation":input.operation,"result":result}))
        }.await;
    client.shutdown().await;
    Ok(ToolOutput::new(serde_json::to_string_pretty(&result?)?))
}
