// Purpose: Validate and save a named provider profile from jcode provider add.
// Invariants: A remote provider needs an API key source. An existing profile needs the overwrite flag.
// Outbound module/file tree:
// src/cli/commands/provider_setup.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: toml [runtime]
// ├── src/cli/args.rs
// ├── src/cli/commands/provider_setup/tests.rs
// └── src/cli/commands/provider_setup/toml_edit.rs
use anyhow::{Context, Result};
use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;

use crate::cli::args::ProviderAuthArg;
use crate::config::{
    Config, NamedProviderAuth, NamedProviderConfig, NamedProviderModelConfig, NamedProviderType,
};
use crate::provider_catalog::{
    api_base_uses_localhost, is_safe_env_file_name, is_safe_env_key_name, normalize_api_base,
    resolve_login_provider, save_named_api_key,
};

mod toml_edit;
use toml_edit::{
    append_profile_section, auth_label, remove_named_provider_sections, upsert_provider_defaults,
};

#[derive(Debug)]
pub(crate) struct ProviderAddOptions {
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub context_window: Option<usize>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub api_key_stdin: bool,
    pub no_api_key: bool,
    pub auth: Option<ProviderAuthArg>,
    pub auth_header: Option<String>,
    pub env_file: Option<String>,
    pub set_default: bool,
    pub overwrite: bool,
    pub provider_routing: bool,
    pub model_catalog: bool,
    pub json: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProviderSetupReport {
    status: &'static str,
    profile: String,
    config_path: String,
    api_base: String,
    model: String,
    api_key_env: Option<String>,
    env_file: Option<String>,
    env_file_path: Option<String>,
    api_key_stored: bool,
    auth: String,
    default_set: bool,
    run_command: String,
    auth_test_command: String,
}

pub(crate) fn run_provider_add_command(options: ProviderAddOptions) -> Result<()> {
    let emit_json = options.json;
    let report = configure_provider_profile(options)?;

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("Added provider profile '{}'", report.profile);
        println!("  config: {}", report.config_path);
        println!("  base:   {}", report.api_base);
        println!("  model:  {}", report.model);
        println!("  auth:   {}", report.auth);
        if let Some(env_file_path) = &report.env_file_path {
            if report.api_key_stored {
                println!(
                    "  key:    {} in {}",
                    report.api_key_env.as_deref().unwrap_or("API key"),
                    env_file_path
                );
            } else {
                println!(
                    "  key:    {} (also reads {})",
                    report.api_key_env.as_deref().unwrap_or("API key"),
                    env_file_path
                );
            }
        } else if let Some(api_key_env) = &report.api_key_env {
            println!("  key:    environment variable {}", api_key_env);
        }
        if report.default_set {
            println!("  default: yes");
        }
        println!();
        println!("Run:       {}", report.run_command);
        println!("Validate:  {}", report.auth_test_command);
    }

    Ok(())
}

pub(crate) fn configure_provider_profile(
    options: ProviderAddOptions,
) -> Result<ProviderSetupReport> {
    let name = validate_profile_name(&options.name)?;
    ensure_profile_name_not_reserved(&name)?;

    let api_base = normalize_api_base(&options.base_url).ok_or_else(|| {
        anyhow::anyhow!(
            "Invalid --base-url '{}'. Use https://... or http://localhost/127.0.0.1/private-LAN for local servers.",
            options.base_url
        )
    })?;
    let model = options.model.trim().to_string();
    if model.is_empty() {
        anyhow::bail!("--model cannot be empty");
    }
    if matches!(options.context_window, Some(0)) {
        anyhow::bail!("--context-window must be greater than 0");
    }

    let api_key = read_api_key(&options)?;
    let auth = resolve_auth_mode(&options, api_key.as_deref(), &api_base)?;
    let uses_auth = !matches!(auth, NamedProviderAuth::None);

    if !uses_auth && options.auth_header.is_some() {
        anyhow::bail!("--auth-header can only be used with --auth api-key");
    }
    if !matches!(auth, NamedProviderAuth::Header) && options.auth_header.is_some() {
        anyhow::bail!("--auth-header requires --auth api-key");
    }

    let api_key_env = if uses_auth {
        Some(resolve_api_key_env(&name, options.api_key_env.as_deref())?)
    } else {
        None
    };

    let env_file = if uses_auth && (api_key.is_some() || options.env_file.is_some()) {
        Some(resolve_env_file(&name, options.env_file.as_deref())?)
    } else {
        None
    };

    if uses_auth
        && api_key.is_none()
        && options.api_key_env.is_none()
        && options.env_file.is_none()
        && !api_base_uses_localhost(&api_base)
    {
        anyhow::bail!(
            "Remote provider '{}' needs an API key source. Use --api-key-env NAME, --api-key-stdin, --api-key VALUE, or --auth none if this endpoint truly needs no auth.",
            name
        );
    }

    let api_key_stored = api_key.is_some() && env_file.is_some();

    let profile = NamedProviderConfig {
        provider_type: NamedProviderType::OpenAiCompatible,
        base_url: api_base.clone(),
        api: None,
        auth: auth.clone(),
        auth_header: match auth {
            NamedProviderAuth::Header => options
                .auth_header
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToString::to_string),
            _ => None,
        },
        headers: std::collections::BTreeMap::new(),
        api_key_env: api_key_env.clone(),
        api_key: None,
        env_file: env_file.clone(),
        default_model: Some(model.clone()),
        requires_api_key: Some(uses_auth),
        provider_routing: options.provider_routing,
        model_catalog: options.model_catalog,
        allow_provider_pinning: options.provider_routing,
        models: vec![NamedProviderModelConfig {
            id: model.clone(),
            reasoning: None,
            reasoning_effort: None,
            context_window: options.context_window,
            input: Vec::new(),
            ..Default::default()
        }],
        extra_body: None,
        thinking_prefill: None,
        prefill_name: None,
        thinking_prefill_non_kimi: false,
        supports_reasoning_effort: None,
        disable_reasoning_heuristics: false,
    };

    let config_path = Config::path().ok_or_else(|| anyhow::anyhow!("No config path"))?;
    // Only a missing file is an empty config: one we cannot read must not be overwritten below.
    let content = match std::fs::read_to_string(&config_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        other => other.with_context(|| {
            format!(
                "failed to read existing config at {}",
                config_path.display()
            )
        })?,
    };
    let existing = parse_config_or_default(&content).with_context(|| {
        format!(
            "failed to parse existing config at {}",
            config_path.display()
        )
    })?;
    if existing.providers.contains_key(&name) && !options.overwrite {
        anyhow::bail!(
            "Provider profile '{}' already exists. Re-run with --overwrite to replace it.",
            name
        );
    }

    let mut updated = if options.overwrite {
        remove_named_provider_sections(&content, &name)
    } else {
        content
    };
    if options.set_default {
        updated = upsert_provider_defaults(updated, &name, &model);
    }
    updated = append_profile_section(updated, &name, &profile);

    toml::from_str::<Config>(&updated).with_context(|| {
        format!(
            "generated provider config for '{}' was not valid TOML",
            name
        )
    })?;

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Only after every check: a refused add must not replace the stored key.
    if let (Some(key), Some(env_key), Some(file_name)) = (
        api_key.as_deref(),
        api_key_env.as_deref(),
        env_file.as_deref(),
    ) {
        save_named_api_key(file_name, env_key, key)?;
    }
    std::fs::write(&config_path, updated)?;

    let env_file_path = env_file
        .as_deref()
        .map(|file| crate::storage::app_config_dir().map(|dir| dir.join(file)))
        .transpose()?
        .map(path_to_string);

    let command_prefix = format!(
        "jcode --provider-profile {} --model {}",
        shell_quote(&name),
        shell_quote(&model)
    );
    Ok(ProviderSetupReport {
        status: "ok",
        profile: name,
        config_path: path_to_string(config_path),
        api_base,
        model,
        api_key_env,
        env_file,
        env_file_path,
        api_key_stored,
        auth: auth_label(&auth).to_string(),
        default_set: options.set_default,
        run_command: format!("{command_prefix} run 'hello'"),
        auth_test_command: format!("{command_prefix} auth-test"),
    })
}

fn parse_config_or_default(content: &str) -> Result<Config> {
    if content.trim().is_empty() {
        Ok(Config::default())
    } else {
        Ok(toml::from_str::<Config>(content)?)
    }
}

fn validate_profile_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        anyhow::bail!("provider profile name cannot be empty");
    }
    if name.len() > 64 {
        anyhow::bail!("provider profile name must be at most 64 characters");
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        anyhow::bail!("provider profile name cannot be empty");
    };
    if !first.is_ascii_alphanumeric() {
        anyhow::bail!("provider profile name must start with a letter or number");
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        anyhow::bail!("provider profile name may only contain ASCII letters, numbers, '-' and '_'");
    }
    Ok(name.to_string())
}

fn ensure_profile_name_not_reserved(name: &str) -> Result<()> {
    const RESERVED_PROVIDER_NAMES: &[&str] = &[
        "auto",
        "claude-subprocess",
        "compat",
        "custom",
        "azure-openai",
        "aoai",
    ];
    if resolve_login_provider(name).is_some()
        || RESERVED_PROVIDER_NAMES
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        anyhow::bail!(
            "'{}' is a built-in provider id or alias. Choose a non-reserved profile name such as '{}-api'.",
            name,
            name
        );
    }
    Ok(())
}

fn read_api_key(options: &ProviderAddOptions) -> Result<Option<String>> {
    if options.api_key_stdin {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        let key = input.trim().to_string();
        if key.is_empty() {
            anyhow::bail!("--api-key-stdin was set, but stdin was empty");
        }
        Ok(Some(key))
    } else {
        Ok(options
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(ToString::to_string))
    }
}

fn resolve_auth_mode(
    options: &ProviderAddOptions,
    api_key: Option<&str>,
    api_base: &str,
) -> Result<NamedProviderAuth> {
    if options.no_api_key {
        return Ok(NamedProviderAuth::None);
    }
    if matches!(options.auth, Some(ProviderAuthArg::None)) {
        if api_key.is_some() || options.api_key_env.is_some() || options.env_file.is_some() {
            anyhow::bail!("--auth none cannot be combined with API key options");
        }
        return Ok(NamedProviderAuth::None);
    }
    if options.auth.is_none()
        && api_key.is_none()
        && options.api_key_env.is_none()
        && options.env_file.is_none()
        && api_base_uses_localhost(api_base)
    {
        return Ok(NamedProviderAuth::None);
    }

    Ok(match options.auth.unwrap_or(ProviderAuthArg::Bearer) {
        ProviderAuthArg::Bearer => NamedProviderAuth::Bearer,
        ProviderAuthArg::ApiKey => NamedProviderAuth::Header,
        ProviderAuthArg::None => NamedProviderAuth::None,
    })
}

fn resolve_api_key_env(name: &str, configured: Option<&str>) -> Result<String> {
    let env_name = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| derived_api_key_env(name));
    if !is_safe_env_key_name(&env_name) {
        anyhow::bail!(
            "Invalid --api-key-env '{}'. Use uppercase letters, numbers, and underscores only.",
            env_name
        );
    }
    Ok(env_name)
}

fn resolve_env_file(name: &str, configured: Option<&str>) -> Result<String> {
    let file = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("provider-{}.env", name));
    if !is_safe_env_file_name(&file) {
        anyhow::bail!(
            "Invalid --env-file '{}'. Use a file name only, with letters, numbers, '.', '_' or '-'.",
            file
        );
    }
    Ok(file)
}

fn derived_api_key_env(name: &str) -> String {
    let suffix = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!("JCODE_PROVIDER_{}_API_KEY", suffix)
}

fn shell_quote(value: &str) -> String {
    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':'))
    {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn path_to_string(path: PathBuf) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests;
