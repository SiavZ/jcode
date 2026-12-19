// Purpose: Load plugin manifests, expand configuration variables and select the server matching the requested extension.
// Invariants: Constrain config paths to the plugin, read bounded regular files and keep unrelated invalid servers from hiding valid matches.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/lsp/config.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

pub(super) const MAX_MESSAGE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ServerConfig {
    pub(super) command: String,
    #[serde(default)]
    pub(super) args: Vec<String>,
    #[serde(default)]
    pub(super) env: BTreeMap<String, String>,
    pub(super) extension_to_language: BTreeMap<String, String>,
    #[serde(default)]
    pub(super) initialization_options: Option<Value>,
    #[serde(default)]
    pub(super) settings: Option<Value>,
    #[serde(default)]
    transport: Option<String>,
}

#[derive(Debug)]
pub(super) struct PluginServer {
    pub(super) name: String,
    pub(super) root: PathBuf,
    pub(super) config: ServerConfig,
    pub(super) plugin: Option<jcode_base::plugin::PluginRoot>,
}

#[cfg(test)]
pub(super) fn expand(value: &str, root: &Path, workspace: &Path) -> Result<String> {
    expand_string_with_data(value, root, workspace, false, None)
}

fn expand_string_with_data(
    value: &str,
    root: &Path,
    workspace: &Path,
    preserve_missing: bool,
    data: Option<&Path>,
) -> Result<String> {
    let mut result = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        result.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        let end = tail
            .find('}')
            .context("Unclosed LSP configuration variable")?;
        let name = &tail[..end];
        let replacement = match name {
            "CLAUDE_PLUGIN_DATA" => data
                .context("Missing plugin data identity")?
                .to_string_lossy()
                .into_owned(),
            "CLAUDE_PLUGIN_ROOT" | "JCODE_PLUGIN_ROOT" => root.to_string_lossy().into_owned(),
            "CLAUDE_PROJECT_DIR" | "JCODE_PROJECT_DIR" | "workspaceFolder" => {
                workspace.to_string_lossy().into_owned()
            }
            _ => match jcode_env::var(name) {
                Ok(value) => value,
                Err(_) if preserve_missing => format!("${{{name}}}"),
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("Unresolved LSP configuration variable: {name}"));
                }
            },
        };
        result.push_str(&replacement);
        rest = &tail[end + 1..];
    }
    result.push_str(rest);
    Ok(result)
}

#[cfg(test)]
pub(super) fn expand_json(value: &mut Value, root: &Path, workspace: &Path) -> Result<()> {
    expand_json_with_data(value, root, workspace, None)
}

fn expand_json_with_data(
    value: &mut Value,
    root: &Path,
    workspace: &Path,
    data: Option<&Path>,
) -> Result<()> {
    match value {
        Value::String(s) => *s = expand_string_with_data(s, root, workspace, true, data)?,
        Value::Array(items) => {
            for item in items {
                expand_json_with_data(item, root, workspace, data)?;
            }
        }
        Value::Object(items) => {
            for item in items.values_mut() {
                expand_json_with_data(item, root, workspace, data)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn open_regular_file(path: &Path) -> Result<std::fs::File> {
    ensure!(
        std::fs::metadata(path)?.is_file(),
        "LSP input must be a regular file"
    );
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A path can become a FIFO after the preflight. Reject it without
        // leaving an open/read thread blocked after cancellation.
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    // Other platforms retain the preflight and descriptor check, without
    // the Unix guarantee that opening a swapped named pipe cannot block.
    let file = options.open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "LSP input must be a regular file"
    );
    Ok(file)
}

pub(super) fn read_config_file(root: &Path, relative: &str) -> Result<Value> {
    let relative = relative
        .strip_prefix("${CLAUDE_PLUGIN_ROOT}/")
        .unwrap_or(relative);
    ensure!(
        !Path::new(relative).is_absolute(),
        "Plugin LSP config path must be relative"
    );
    let path = root
        .join(relative)
        .canonicalize()
        .with_context(|| format!("Read plugin LSP config {relative}"))?;
    ensure!(
        path.starts_with(root),
        "Plugin LSP config escapes plugin root"
    );
    let file = open_regular_file(&path)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, (MAX_MESSAGE + 1) as u64),
        &mut bytes,
    )?;
    ensure!(bytes.len() <= MAX_MESSAGE, "Plugin LSP config too large");
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) fn matching_plugin_server(
    workspace: &Path,
    extension: &str,
    selected: Option<&str>,
    plugins: impl IntoIterator<Item = jcode_base::plugin::PluginRoot>,
) -> Result<PluginServer> {
    let mut matches = Vec::new();
    let mut errors = Vec::new();
    for plugin in plugins {
        let namespace = format!("{}/{}", plugin.marketplace, plugin.name);
        if selected.is_some_and(|name| !name.starts_with(&format!("{namespace}:"))) {
            continue;
        }
        match load_servers_with_plugin(&plugin.root, &namespace, workspace, Some(&plugin)) {
            Ok(servers) => {
                for server in servers {
                    match server {
                        Ok(server)
                            if server.config.extension_to_language.contains_key(extension)
                                && selected.is_none_or(|name| name == server.name) =>
                        {
                            matches.push(server)
                        }
                        Ok(_) => {}
                        Err(error) => errors.push(format!("{error:#}")),
                    }
                }
            }
            Err(error) => errors.push(format!("{namespace}: {error:#}")),
        }
    }
    ensure!(
        !matches.is_empty(),
        "No enabled plugin language server matches {extension}. {}",
        errors.join("; ")
    );
    ensure!(
        matches.len() == 1,
        "Multiple plugin language servers match; set server to one of: {}",
        matches
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(matches.remove(0))
}

#[cfg(test)]
pub(super) fn matching_server(
    workspace: &Path,
    extension: &str,
    selected: Option<&str>,
    plugins: impl IntoIterator<Item = (PathBuf, String)>,
) -> Result<PluginServer> {
    let mut matches = Vec::new();
    let mut errors = Vec::new();
    for (root, namespace) in plugins {
        if selected.is_some_and(|name| !name.starts_with(&format!("{namespace}:"))) {
            continue;
        }
        match load_servers_with_plugin(&root, &namespace, workspace, None) {
            Ok(servers) => {
                for server in servers {
                    match server {
                        Ok(server)
                            if server.config.extension_to_language.contains_key(extension)
                                && selected.is_none_or(|name| name == server.name) =>
                        {
                            matches.push(server)
                        }
                        Ok(_) => {}
                        Err(error) => errors.push(format!("{error:#}")),
                    }
                }
            }
            Err(error) => errors.push(format!("{namespace}: {error:#}")),
        }
    }
    ensure!(
        !matches.is_empty(),
        "No enabled plugin language server matches {extension}. {}",
        errors.join("; ")
    );
    ensure!(
        matches.len() == 1,
        "Multiple plugin language servers match; set server to one of: {}",
        matches
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(matches.remove(0))
}

#[cfg(test)]
pub(super) fn load_servers(
    root: &Path,
    namespace: &str,
    workspace: &Path,
) -> Result<Vec<PluginServer>> {
    load_servers_with_plugin(root, namespace, workspace, None)?
        .into_iter()
        .collect()
}

fn load_servers_with_plugin(
    root: &Path,
    namespace: &str,
    workspace: &Path,
    plugin: Option<&jcode_base::plugin::PluginRoot>,
) -> Result<Vec<Result<PluginServer>>> {
    let manifest = read_config_file(root, ".claude-plugin/plugin.json")?;
    let mut sources = Vec::new();
    if root.join(".lsp.json").exists() {
        sources.push(read_config_file(root, ".lsp.json")?);
    }
    if let Some(declared) = manifest.get("lspServers") {
        match declared {
            Value::String(path) => sources.push(read_config_file(root, path)?),
            Value::Array(paths) => {
                for path in paths {
                    match path {
                        Value::String(path) => sources.push(read_config_file(root, path)?),
                        Value::Object(_) => sources.push(path.clone()),
                        _ => bail!("LSP config entry must be a path or server map"),
                    }
                }
            }
            Value::Object(_) => sources.push(declared.clone()),
            _ => bail!("lspServers must be an object, path or array of paths"),
        }
    }
    let mut configs = BTreeMap::new();
    for source in sources {
        for (key, value) in source
            .as_object()
            .context("Plugin LSP configuration must be an object")?
        {
            ensure!(!key.is_empty(), "Empty plugin LSP server name");
            configs.insert(key.clone(), value.clone());
        }
    }
    Ok(configs
        .into_iter()
        .map(|(key, value)| {
            let result = (|| -> Result<PluginServer> {
                let data = plugin.map(jcode_base::plugin::data_path).transpose()?;
                let config: ServerConfig = serde_json::from_value(value)?;
                let mut config = config;
                config.command = expand_string_with_data(
                    &config.command,
                    root,
                    workspace,
                    false,
                    data.as_deref(),
                )?;
                for arg in &mut config.args {
                    *arg = expand_string_with_data(arg, root, workspace, false, data.as_deref())?;
                }
                for (key, value) in &mut config.env {
                    // The reserved value is host-owned, including when the manifest
                    // tries to supply unresolved environment syntax in its place.
                    if key == "CLAUDE_PLUGIN_DATA" && data.is_some() {
                        continue;
                    }
                    *value =
                        expand_string_with_data(value, root, workspace, false, data.as_deref())?;
                }
                if let Some(value) = &mut config.initialization_options {
                    expand_json_with_data(value, root, workspace, data.as_deref())?;
                }
                if let Some(value) = &mut config.settings {
                    expand_json_with_data(value, root, workspace, data.as_deref())?;
                }
                if let Some(data) = data {
                    config.env.insert(
                        "CLAUDE_PLUGIN_DATA".into(),
                        data.to_string_lossy().into_owned(),
                    );
                }
                ensure!(!config.command.trim().is_empty(), "Empty LSP command");
                ensure!(
                    config.transport.as_deref().is_none_or(|t| t == "stdio"),
                    "Only stdio plugin LSP transport is supported"
                );
                ensure!(
                    !config.extension_to_language.is_empty(),
                    "LSP extensionToLanguage is required"
                );
                Ok(PluginServer {
                    name: format!("{namespace}:{key}"),
                    root: root.into(),
                    config,
                    plugin: plugin.cloned(),
                })
            })();
            result.with_context(|| format!("Plugin LSP {namespace}:{key}"))
        })
        .collect())
}
