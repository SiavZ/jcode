// Purpose: Guide the user through creating or importing a Google OAuth client.
// Invariants: The client stays staged until login succeeds. The secret is read without echo.
// Outbound module/file tree:
// src/cli/login/google/client_setup.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/login/google.rs
use super::*;
use std::time::{Duration, SystemTime};

/// How long to watch Downloads for the OAuth client JSON.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(600);

/// Create (or reuse) a Google Cloud project, enable APIs, guide the OAuth
/// client creation, and import the downloaded client JSON.
pub(super) fn run_client_setup(
    services: &[GoogleService],
    no_browser: bool,
) -> Result<GoogleCredentials> {
    // A client JSON downloaded earlier can be imported right away.
    if let Some((path, parsed)) = setup::find_client_json(&setup::default_download_dirs(), None) {
        eprintln!("Found an OAuth client file: {}", path.display());
        if prompt("Use it? [Y/n]: ")?
            .to_ascii_lowercase()
            .starts_with('n')
        {
            eprintln!();
        } else {
            return import_client(&parsed, services);
        }
    }

    eprintln!("How do you want to set up the OAuth client?\n");
    eprintln!("  [1] Guided setup (recommended): jcode opens each page and imports the download");
    eprintln!("  [2] I already have a client ID and secret to paste");
    eprintln!("  [3] I have a downloaded client JSON at a specific path\n");
    match prompt("Choose [1/2/3] (default: 1): ")?.as_str() {
        "2" => paste_credentials(),
        "3" => import_from_path(services),
        _ => guided_setup(services, no_browser),
    }
}

fn guided_setup(services: &[GoogleService], no_browser: bool) -> Result<GoogleCredentials> {
    let project = prepare_project(services, no_browser)?;
    let project = project.as_deref();

    eprintln!("\n── Configure the consent screen ──\n");
    let consent = setup::consent_screen_url(project);
    open_page(&consent, no_browser);
    eprintln!("  If it says \"Google Auth Platform not configured yet\", click Get Started:");
    eprintln!("  - App name: jcode. Support and contact email: yours.");
    eprintln!("  - Audience: External (or Internal for a Workspace account that allows it).");
    eprintln!("  - Agree to the policy, then Create. Skip adding scopes; jcode requests them.");
    pause("\n  When the consent screen is created:")?;

    eprintln!("\n── Publish the app ──\n");
    open_page(&setup::audience_url(project), no_browser);
    eprintln!(
        "  Click \"Publish app\" and confirm.\n  Why: in Testing mode Google expires the login every 7 days. Publishing\n  your own app needs no Google review."
    );
    pause("\n  When it shows \"In production\":")?;

    eprintln!("\n── Create the OAuth client ──\n");
    let since = SystemTime::now();
    open_page(&setup::create_client_url(project), no_browser);
    eprintln!("  - Application type: Desktop app. Name: jcode. Click Create.");
    eprintln!("  - In the dialog, click \"Download JSON\".");
    eprintln!("\n  Waiting for client_secret_*.json in your Downloads folder...");
    eprintln!("  (Press Ctrl+C to stop and use `jcode login google --setup` again later.)");

    let dirs = setup::default_download_dirs();
    let mut ticks = 0u32;
    match setup::wait_for_client_json(&dirs, since, DOWNLOAD_WAIT, || {
        ticks += 1;
        if ticks.is_multiple_of(30) {
            eprintln!("  Still waiting ({}s)...", ticks);
        }
        true
    }) {
        Some((path, parsed)) => {
            eprintln!("  ✓ Found {}", path.display());
            import_client(&parsed, services)
        }
        None => {
            eprintln!("\n  No download detected.");
            import_from_path(services)
        }
    }
}

/// Use gcloud to create a project and enable APIs when it is installed and
/// signed in. Otherwise open the console pages. Returns the project id when
/// known, so later links preselect it.
fn prepare_project(services: &[GoogleService], no_browser: bool) -> Result<Option<String>> {
    let gcloud = setup::gcloud_status();
    if gcloud.usable() {
        eprintln!(
            "\ngcloud is signed in as {}.",
            gcloud.account.as_deref().unwrap_or("?")
        );
        let default_choice = if gcloud.project.is_some() { "2" } else { "1" };
        eprintln!("  [1] Create a new project for jcode (recommended)");
        if let Some(p) = &gcloud.project {
            eprintln!("  [2] Use the current gcloud project: {p}");
        }
        eprintln!("  [3] Skip gcloud and do it in the browser");
        let choice = prompt(&format!("Choose (default: {default_choice}): "))?;
        let choice = if choice.is_empty() {
            default_choice.to_string()
        } else {
            choice
        };
        let project = match choice.as_str() {
            "2" if gcloud.project.is_some() => gcloud.project.clone(),
            "3" => None,
            _ => {
                let seed = (SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
                    % 1_000_000) as u32;
                let id = setup::suggest_project_id(setup::DEFAULT_PROJECT_NAME, seed);
                eprintln!("Creating project {id}...");
                match setup::gcloud_create_project(&id, setup::DEFAULT_PROJECT_NAME) {
                    Ok(id) => Some(id),
                    Err(err) => {
                        eprintln!("{err:#}\nFalling back to the browser.");
                        None
                    }
                }
            }
        };
        if let Some(project) = &project {
            eprintln!("Enabling APIs in {project}...");
            match setup::gcloud_enable_apis(project, services) {
                Ok(()) => {
                    eprintln!("✓ Enabled {}", api_names(services));
                    return Ok(Some(project.clone()));
                }
                Err(err) => {
                    eprintln!("{err:#}\nEnable them in the browser instead.");
                    open_page(&setup::enable_apis_url(services, Some(project)), no_browser);
                    pause("  When the APIs are enabled:")?;
                    return Ok(Some(project.clone()));
                }
            }
        }
    } else if gcloud.installed {
        eprintln!("\nTip: run `gcloud auth login` first and jcode will create the project and");
        eprintln!("enable the APIs for you.");
    }

    eprintln!("\n── Create a Google Cloud project ──\n");
    open_page(setup::project_create_url(), no_browser);
    eprintln!("  Name it \"jcode\" and click Create. Skip this if you want to reuse a project.");
    let project = prompt("\n  Project ID (shown under the name; Enter to skip): ")?;
    let project = (!project.is_empty()).then_some(project);

    eprintln!("\n── Enable the APIs ──\n");
    open_page(
        &setup::enable_apis_url(services, project.as_deref()),
        no_browser,
    );
    eprintln!(
        "  Confirm the project and click Enable ({}).",
        api_names(services)
    );
    pause("\n  When the APIs are enabled:")?;
    Ok(project)
}

fn api_names(services: &[GoogleService]) -> String {
    services
        .iter()
        .map(|s| s.label())
        .collect::<Vec<_>>()
        .join(", ")
}

fn open_page(url: &str, no_browser: bool) {
    let opened = maybe_open_browser(url, no_browser);
    eprintln!("  {} {url}", if opened { "Opened:" } else { "Open:" });
}

fn import_client(
    parsed: &setup::ClientJson,
    services: &[GoogleService],
) -> Result<GoogleCredentials> {
    if !parsed.desktop {
        eprintln!("  Warning: this is a \"Web application\" client. jcode needs a \"Desktop app\"");
        eprintln!("  client for its local sign-in redirect. Create one with type Desktop app.");
        if !prompt("  Import anyway? [y/N]: ")?
            .to_ascii_lowercase()
            .starts_with('y')
        {
            anyhow::bail!(
                "Create a Desktop app OAuth client and run `jcode login google --setup`."
            );
        }
    }
    eprintln!("  ✓ OAuth client staged until login succeeds");
    if let Some(project) = &parsed.project_id {
        // The client JSON names its project: make sure the APIs are on there.
        eprintln!(
            "  Project: {project}. If an API is not enabled yet: {}\n",
            setup::enable_apis_url(services, Some(project))
        );
    }
    Ok(parsed.credentials.clone())
}

fn import_from_path(services: &[GoogleService]) -> Result<GoogleCredentials> {
    let raw = prompt("\nPath to the downloaded client JSON: ")?;
    let path = match raw.strip_prefix("~/") {
        Some(rest) => jcode_env::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| PathBuf::from(&raw)),
        None => PathBuf::from(&raw),
    };
    let data = std::fs::read_to_string(&path)
        .with_context(|| format!("Could not read file: {}", path.display()))?;
    let parsed = setup::parse_client_json(&data).context(
        "Not an OAuth client JSON. Download it from the OAuth client's page in Google Cloud Console.",
    )?;
    import_client(&parsed, services)
}

fn paste_credentials() -> Result<GoogleCredentials> {
    let client_id = prompt("\nClient ID (ends with .apps.googleusercontent.com): ")?;
    if client_id.is_empty() {
        anyhow::bail!("No client ID provided.");
    }
    eprint!("Client secret (input hidden): ");
    io::stderr().flush()?;
    let client_secret = read_secret_line()?.trim().to_string();
    if client_secret.is_empty() {
        anyhow::bail!("No client secret provided.");
    }
    eprintln!("✓ Credentials staged until login succeeds");
    Ok(GoogleCredentials {
        client_id,
        client_secret,
    })
}
