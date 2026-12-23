// Purpose: Bound host reads, redact configuration and atomically persist validated edits.
// Invariants: Reject private paths and symlink writes, retain unknown tables and never overwrite malformed configuration.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_host/files.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_host/files.rs
// └── crates/jcode-app-core/src/server/runtime_ssh_host.rs
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const MAX_VIEW: usize = 64 * 1024;

/// Reject credential locations before and after canonicalization, including symlink aliases.
pub(super) fn sensitive_path(path: &Path) -> bool {
    let private_home = path.components().any(|p| {
        matches!(
            p.as_os_str().to_str(),
            Some(".jcode" | ".config" | ".local")
        )
    }) && path.file_name().and_then(|p| p.to_str()) != Some("swarm-prompt.md");
    private_home
        || path.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_ascii_lowercase();
            matches!(
                name.as_str(),
                ".ssh"
                    | ".aws"
                    | ".azure"
                    | ".gnupg"
                    | ".kube"
                    | ".docker"
                    | "config.toml"
                    | "auth"
                    | "credentials"
                    | "auth.json"
                    | "credentials.json"
                    | "credentials.toml"
                    | "accounts.json"
                    | "accounts"
                    | "secrets"
                    | "token"
                    | "tokens"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
                    | ".git-credentials"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
                    | "shadow"
                    | "gshadow"
                    | "master.passwd"
            ) || name == ".env"
                || name.starts_with(".env.")
                || name.ends_with(".pem")
                || name.ends_with(".key")
                || name.ends_with(".p12")
                || name.contains("credential")
                || name.contains("secret")
                || name.contains("token")
        })
}

pub(super) fn bounded_read(path: &Path) -> Result<String> {
    let canonical = path.canonicalize().context("Cannot resolve remote file")?;
    if sensitive_path(path) || sensitive_path(&canonical) {
        bail!("Refusing to transmit a credential/private-auth file over remote file viewing");
    }
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|root| canonical.starts_with(root))
    {
        bail!("Remote viewing does not expose device or process files");
    }
    if !std::fs::metadata(&canonical)?.is_file() {
        bail!("Remote viewing requires a regular file");
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(&canonical)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        bail!("Remote viewing requires a regular file");
    }
    if metadata.len() > MAX_VIEW as u64 {
        bail!("Remote file exceeds the 64 KiB viewing limit");
    }
    let mut bytes = Vec::new();
    file.take(MAX_VIEW as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_VIEW {
        bail!("Remote file exceeds the 64 KiB viewing limit");
    }
    let text = String::from_utf8(bytes).context("Remote viewing supports UTF-8 text only")?;
    if text.contains('\0') || text.contains("PRIVATE KEY-----") {
        bail!("Refusing binary or private-key content");
    }
    Ok(text)
}

pub(super) fn display_text(text: &str) -> String {
    // Terminal escape sequences and bidi controls must not become UI instructions.
    text.chars()
        .map(|c| {
            if (c.is_control() && c != '\n' && c != '\t')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

pub(super) fn file_result(path: &Path) -> Result<(Value, String)> {
    let text = display_text(&bounded_read(path)?);
    Ok((
        json!({"path": path.display().to_string(), "contents": text, "host_owned": true}),
        format!("Remote file: {}\n\n{}", path.display(), text),
    ))
}

pub(super) fn config_path() -> Result<PathBuf> {
    crate::config::Config::path().context("No host config directory")
}

/// Redact sensitive keys recursively, including custom nested auth values.
pub(super) fn redact(value: &mut toml::Value) {
    match value {
        toml::Value::Table(table) => {
            for (key, value) in table {
                let key = key.to_ascii_lowercase();
                if [
                    "secret",
                    "token",
                    "password",
                    "api_key",
                    "credential",
                    "authorization",
                ]
                .iter()
                .any(|s| key.contains(s))
                {
                    *value = toml::Value::String("[redacted]".into());
                } else {
                    redact(value);
                }
            }
        }
        toml::Value::Array(values) => values.iter_mut().for_each(redact),
        _ => {}
    }
}

pub(super) fn config_view(path: &Path) -> Result<(Value, String)> {
    let contents = if path.exists() {
        // Config is a deliberate exception to the general viewer, with key redaction.
        let metadata = std::fs::metadata(path)?;
        if !metadata.is_file() || metadata.len() > MAX_VIEW as u64 {
            bail!("Host config is not a regular file under 64 KiB");
        }
        let mut content = String::new();
        std::fs::File::open(path)?
            .take(MAX_VIEW as u64 + 1)
            .read_to_string(&mut content)?;
        if content.len() > MAX_VIEW {
            bail!("Host config exceeds 64 KiB");
        }
        let mut parsed: toml::Value = content
            .parse()
            .context("Host config is malformed; refusing to expose unredacted contents")?;
        redact(&mut parsed);
        toml::to_string_pretty(&parsed)?
    } else {
        crate::config::Config::default_config_file_contents()
    };
    let contents = display_text(&contents);
    Ok((
        json!({"path": path.display().to_string(), "contents": contents, "host_owned": true}),
        format!(
            "Host config: {}\n\n{}\nUse /config set <dotted.key> <value> to edit on the host. Secret values are redacted.",
            path.display(),
            contents
        ),
    ))
}

pub(super) fn config_set(path: &Path, key: &str, raw: &str) -> Result<()> {
    let mut schema = serde_json::to_value(crate::config::Config::default())?;
    let parts: Vec<_> = key.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        bail!("Use a known dotted config key such as display.centered");
    }
    let mut target = &mut schema;
    for part in &parts {
        target = target
            .get_mut(*part)
            .with_context(|| format!("Unknown config key: {key}"))?;
    }
    let parsed = format!("value = {raw}")
        .parse::<toml::Value>()
        .map_or_else(|_| Some(toml::Value::String(raw.into())), Some)
        .and_then(|v| v.get("value").cloned())
        .unwrap_or_else(|| toml::Value::String(raw.into()));
    *target = serde_json::to_value(&parsed)?;
    let _: crate::config::Config =
        serde_json::from_value(schema).context("Invalid config value")?;
    let mut document: toml::Value = if path.exists() {
        let metadata = std::fs::metadata(path)?;
        if !metadata.is_file() || metadata.len() > MAX_VIEW as u64 {
            bail!("Host config must be a regular file under 64 KiB");
        }
        let mut content = String::new();
        std::fs::File::open(path)?
            .take(MAX_VIEW as u64 + 1)
            .read_to_string(&mut content)?;
        if content.len() > MAX_VIEW {
            bail!("Host config exceeds 64 KiB");
        }
        content
            .parse()
            .context("Refusing to overwrite malformed host config")?
    } else {
        toml::Value::Table(Default::default())
    };
    let mut table = document.as_table_mut().context("Expected config table")?;
    for part in &parts[..parts.len() - 1] {
        table = table
            .entry((*part).to_string())
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .context("Config path is not a table")?;
    }
    table.insert(parts[parts.len() - 1].to_string(), parsed);
    let _: crate::config::Config = document.clone().try_into().context("Invalid host config")?;
    atomic_write(path, toml::to_string_pretty(&document)?.as_bytes())?;
    crate::config::Config::invalidate_cache();
    Ok(())
}

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing parent directory")?;
    std::fs::create_dir_all(parent)?;
    // Refuse existing symlinks rather than silently replacing an unexpected destination.
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("Refusing to overwrite a symlink");
    }
    let temporary = parent.join(format!(".ssh-edit-{}", crate::id::new_id("tmp")));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) = std::fs::remove_file(&temporary)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::debug(&format!(
            "Could not remove failed SSH edit temporary file: {error}"
        ));
    }
    result
}
