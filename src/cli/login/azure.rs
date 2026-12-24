// Purpose: Save the Azure endpoint, deployment and Entra ID or API key settings.
// Invariants: Env file and key names are checked before writing. The file is owner-only.
// Outbound module/file tree:
// src/cli/login/azure.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/login.rs
use super::*;

pub(super) fn login_azure_flow(options: &LoginOptions) -> Result<()> {
    use crate::auth::azure;

    eprintln!("Setting up Azure OpenAI...");
    eprintln!(
        "Reference: OpenCode supports Azure OpenAI with Entra credentials. jcode uses Azure OpenAI's newer `/openai/v1` API with either Microsoft Entra ID or an API key.\n"
    );

    let has_key_input = options.openai_compatible_api_key.is_some()
        || options.openai_compatible_api_key_env.is_some();
    let scripted = options.openai_compatible_api_base.is_some() || !io::stdin().is_terminal();
    let endpoint_raw = match options.openai_compatible_api_base.as_deref() {
        Some(value) => value.trim().to_string(),
        None if scripted => anyhow::bail!(
            "Non-interactive Azure login requires --api-base <endpoint> and --model <deployment>, plus --api-key/--api-key-env (omit for Entra ID)."
        ),
        None => read_line_trimmed(
            "Azure OpenAI endpoint (for example `https://your-resource.openai.azure.com`): ",
        )?,
    };
    let endpoint = azure::normalize_endpoint(&endpoint_raw).ok_or_else(|| {
        anyhow::anyhow!(
            "Invalid Azure OpenAI endpoint. Use https://<resource>.openai.azure.com (or the full /openai/v1 URL)."
        )
    })?;

    let model = match options.openai_compatible_default_model.as_deref() {
        Some(value) => value.trim().to_string(),
        None if scripted => String::new(),
        None => read_line_trimmed(
            "Azure deployment/model name (required, for example `gpt-4.1-nano`): ",
        )?,
    };
    if model.is_empty() {
        anyhow::bail!("No deployment/model name provided.");
    }

    let auth_choice = if has_key_input {
        "2".to_string()
    } else if scripted {
        "1".to_string()
    } else {
        eprintln!("\nAuthentication method:");
        eprintln!("  1. Microsoft Entra ID (recommended)");
        eprintln!("  2. API key");
        read_line_trimmed("Enter 1-2 [1]: ")?
    };
    let use_entra = match auth_choice.trim() {
        "" | "1" => true,
        "2" => false,
        other if other.eq_ignore_ascii_case("entra") || other.eq_ignore_ascii_case("oauth") => true,
        other if other.eq_ignore_ascii_case("key") || other.eq_ignore_ascii_case("api-key") => {
            false
        }
        other => anyhow::bail!("Invalid auth choice '{}'. Use 1 or 2.", other),
    };

    let mut assignments = vec![
        (azure::ENDPOINT_ENV, endpoint),
        (azure::MODEL_ENV, model),
        (
            azure::USE_ENTRA_ENV,
            if use_entra { "1" } else { "0" }.to_string(),
        ),
    ];

    if use_entra {
        eprintln!();
        eprintln!("Using Microsoft Entra ID via Azure's DefaultAzureCredential chain.");
        eprintln!(
            "That means jcode can authenticate via `az login`, managed identity, or Azure environment credentials."
        );
    } else {
        let key = obtain_api_key(options, "Azure OpenAI")?;
        assignments.push((azure::API_KEY_ENV, key));
    }

    save_named_env_vars(azure::ENV_FILE, &assignments)?;
    azure::apply_runtime_env()?;

    eprintln!("\nSuccessfully saved Azure OpenAI configuration!");
    eprintln!(
        "Stored at {}",
        crate::storage::app_config_dir()?
            .join(azure::ENV_FILE)
            .display()
    );
    eprintln!("Base URL: {}", azure::load_endpoint().unwrap_or_default());
    if let Some(model) = azure::load_model() {
        eprintln!("Default deployment/model: {}", model);
    }
    if use_entra {
        eprintln!(
            "Next step: if you're using Azure CLI auth, run `az login` (and ensure your identity has the Cognitive Services OpenAI User role)."
        );
    }
    crate::telemetry::record_auth_success("azure", if use_entra { "entra_id" } else { "api_key" });
    emit_key_login_success(options, "azure", azure::ENV_FILE)
}

fn save_named_env_vars(env_file: &str, vars: &[(&str, String)]) -> Result<()> {
    if !crate::provider_catalog::is_safe_env_file_name(env_file) {
        anyhow::bail!("Invalid env file name: {}", env_file);
    }

    for (key, _) in vars {
        if !crate::provider_catalog::is_safe_env_key_name(key) {
            anyhow::bail!("Invalid API key variable name: {}", key);
        }
    }

    let config_dir = crate::storage::app_config_dir()?;
    std::fs::create_dir_all(&config_dir)?;
    crate::platform::set_directory_permissions_owner_only(&config_dir)?;

    let file_path = config_dir.join(env_file);
    let mut content = String::new();
    for (key, value) in vars {
        content.push_str(&format!("{}={}\n", key, value));
    }
    std::fs::write(&file_path, &content)?;
    crate::platform::set_permissions_owner_only(&file_path)?;

    // File only: these assignments can include secrets (the Azure API key),
    // and a process env copy would shadow later file edits and leak into
    // child processes (#1386). Readers fall back to the env file.
    Ok(())
}
