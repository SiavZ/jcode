// Purpose: Resolve shared configuration paths and inherit selected files into an isolated instance.
// Invariants: Mutable configuration is copied. Rotating login files are linked individually and the destination must be a distinct real directory.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-storage/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-sdk/src/collections.rs
// ├── crates/jcode-sdk/src/launch.rs
// └── crates/jcode-sdk/src/launch/tests.rs
use super::*;

const CREDENTIAL_FILES: &[&str] = &[
    "auth.json",
    "openai-auth.json",
    "antigravity_oauth.json",
    "gemini_oauth.json",
    "google_oauth.json",
    "google_credentials.json",
    "config.toml",
];

const EXTERNAL_CREDENTIAL_FILES: &[&str] = &[
    ".claude/.credentials.json",
    ".codex/auth.json",
    ".gemini/oauth_creds.json",
    ".cursor/auth.json",
    ".config/cursor/auth.json",
    "AppData/Roaming/Cursor/auth.json",
    ".config/Cursor/User/globalStorage/state.vscdb",
    ".config/cursor/User/globalStorage/state.vscdb",
    "Library/Application Support/Cursor/User/globalStorage/state.vscdb",
    "Library/Application Support/cursor/User/globalStorage/state.vscdb",
    "AppData/Roaming/Cursor/User/globalStorage/state.vscdb",
    "AppData/Roaming/cursor/User/globalStorage/state.vscdb",
    ".config/github-copilot/hosts.json",
    ".config/github-copilot/apps.json",
    ".copilot/config.json",
    ".hermes/auth.json",
    ".pi/agent/auth.json",
    ".openclaw/agent/auth.json",
    ".openclaw/credentials/oauth.json",
    ".local/share/opencode/auth.json",
];

/// Resolve the user's normal jcode home before a private instance overrides it.
pub fn user_jcode_home() -> PathBuf {
    jcode_storage::jcode_dir().unwrap_or_else(|_| home_dir().join(".jcode"))
}

fn home_dir() -> PathBuf {
    jcode_env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve the user's platform jcode config directory.
pub fn user_app_config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library/Application Support/jcode")
    }
    #[cfg(target_os = "windows")]
    {
        jcode_env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData/Roaming"))
            .join("jcode")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        jcode_env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("jcode")
    }
}

#[cfg(unix)]
pub(super) fn set_owner_only_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(launch_io)
}

#[cfg(unix)]
fn set_owner_only_file(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(launch_io)
}

#[cfg(not(unix))]
pub(super) fn set_owner_only_dir(_path: &Path) -> Result<()> {
    // Windows access is controlled by inherited ACLs. std does not expose an
    // owner-only ACL operation, and marking a path read-only is not equivalent.
    Ok(())
}

#[cfg(not(unix))]
fn set_owner_only_file(_path: &Path) -> Result<()> {
    Ok(())
}

/// Share rotating login records with an instance and copy mutable config.
/// Returns the instance-relative paths which were inherited.
pub fn inherit_credentials(from_home: &Path, to_home: &Path) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(to_home).map_err(launch_io)?;
    let metadata = fs::symlink_metadata(to_home).map_err(launch_io)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidInstanceHome,
            format!(
                "instance home must be a real directory, not a link or file: {}",
                to_home.display()
            ),
        ));
    }
    if from_home.exists() && fs::canonicalize(from_home).ok() == fs::canonicalize(to_home).ok() {
        return Err(Error::new(
            ErrorKind::InvalidInstanceHome,
            "instance home must be different from the user's jcode home",
        ));
    }

    let mut inherited = Vec::new();
    for name in CREDENTIAL_FILES {
        let source = from_home.join(name);
        if !source.is_file() {
            continue;
        }
        let destination = to_home.join(name);
        if *name == "config.toml" {
            fs::copy(&source, &destination).map_err(launch_io)?;
            set_owner_only_file(&destination)?;
        } else {
            link_credential_file(&source, to_home, Path::new(name))?;
        }
        inherited.push(PathBuf::from(name));
    }

    // Provider env files live in the platform config directory. Link exact
    // files, never the directory, so cleanup cannot traverse into user data.
    if let Ok(entries) = fs::read_dir(user_app_config_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().ends_with(".env") || !entry.path().is_file() {
                continue;
            }
            let relative = PathBuf::from("config").join("jcode").join(&name);
            link_credential_file(&entry.path(), to_home, &relative)?;
            inherited.push(relative);
        }
    }

    let home = home_dir();
    for relative in EXTERNAL_CREDENTIAL_FILES {
        let source = home.join(relative);
        if !source.is_file() {
            continue;
        }
        let instance_relative = PathBuf::from("external").join(relative);
        link_credential_file(&source, to_home, &instance_relative)?;
        inherited.push(instance_relative);
    }

    // OpenClaw's current credential store is per-agent. Enumerate only one
    // agent-id level and only the two filenames its loader recognizes.
    if let Ok(agents) = fs::read_dir(home.join(".openclaw/agents")) {
        for agent in agents.flatten().filter(|entry| entry.path().is_dir()) {
            for name in ["auth-profiles.json", "auth.json"] {
                let relative = PathBuf::from(".openclaw")
                    .join("agents")
                    .join(agent.file_name())
                    .join("agent")
                    .join(name);
                let source = home.join(&relative);
                if source.is_file() {
                    let instance_relative = PathBuf::from("external").join(&relative);
                    link_credential_file(&source, to_home, &instance_relative)?;
                    inherited.push(instance_relative);
                }
            }
        }
    }
    Ok(inherited)
}

pub(super) fn link_credential_file(source: &Path, root: &Path, relative: &Path) -> Result<()> {
    let parent_relative = relative.parent().unwrap_or_else(|| Path::new(""));
    let parent = ensure_instance_directory(root, parent_relative)?;
    let destination = parent.join(relative.file_name().unwrap_or_default());
    let _ = fs::remove_file(&destination);
    link_file(source, &destination)
}

#[cfg(unix)]
pub(super) fn link_file(source: &Path, destination: &Path) -> Result<()> {
    std::os::unix::fs::symlink(source, destination).map_err(launch_io)
}

#[cfg(windows)]
pub(super) fn link_file(source: &Path, destination: &Path) -> Result<()> {
    // Preserve rotating credentials rather than silently creating a stale copy.
    // Windows may require Developer Mode or symlink privileges; report that OS
    // error to the caller when links are unavailable.
    std::os::windows::fs::symlink_file(source, destination).map_err(launch_io)
}

pub(super) fn ensure_instance_directory(root: &Path, relative: &Path) -> Result<PathBuf> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(Error::new(
            ErrorKind::InvalidInstanceHome,
            format!("unsafe instance path: {}", relative.display()),
        ));
    }
    let mut current = root.to_path_buf();
    for part in relative.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                fs::remove_file(&current).map_err(launch_io)?;
                fs::create_dir(&current).map_err(launch_io)?;
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(Error::new(
                    ErrorKind::InvalidInstanceHome,
                    format!(
                        "instance credential path is not a directory: {}",
                        current.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(launch_io)?;
            }
            Err(error) => return Err(launch_io(error)),
        }
        set_owner_only_dir(&current)?;
    }
    Ok(current)
}
