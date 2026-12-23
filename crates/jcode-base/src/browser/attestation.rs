// Purpose: Correlate loopback listeners with native host and browser process evidence on macOS.
// Invariants: Require matching executable paths, user and captured process identity before trusting a reused endpoint.
// Outbound module/file tree:
// crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: macOS lsof [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-app-core/src/tool/browser_macos_live_tests.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_tests.rs
// └── crates/jcode-base/src/browser_tests/probes.rs
use super::*;

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(super) struct RegisteredBridgeHost {
    pub(super) port: u16,
    pub(super) pid: u32,
    #[serde(default)]
    pub(super) browser: Option<String>,
    #[serde(default)]
    pub(super) process: Option<String>,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NativeHostEndpoint {
    pub(super) entry: RegisteredBridgeHost,
    pub(super) host_executable: PathBuf,
    pub(super) parent_executable: PathBuf,
    pub(super) parent_pid: u32,
    pub(super) host_started: (u64, u64),
}

#[cfg(not(any(target_os = "macos", test)))]
pub(super) type NativeHostEndpoint = ();

#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_process_is_exact_browser(path: &std::path::Path, kind: BrowserKind) -> bool {
    #[cfg(target_os = "macos")]
    let clone_root = macos_native_host_temp_dir()
        .parent()
        .map(|parent| parent.join("X"))
        .and_then(|root| std::fs::canonicalize(root).ok());
    #[cfg(not(target_os = "macos"))]
    let clone_root: Option<PathBuf> = None;
    macos_process_is_exact_browser_with_clone_root(path, kind, clone_root.as_deref())
}

#[cfg(any(target_os = "macos", test))]
fn normalize_macos_var_path(path: &std::path::Path) -> PathBuf {
    // macOS /var is an alias of /private/var. No other prefix or filesystem
    // alias is generalized by this matcher.
    match path.strip_prefix("/var") {
        Ok(relative) => std::path::Path::new("/private/var").join(relative),
        Err(_) => path.to_path_buf(),
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_process_is_exact_browser_with_clone_root(
    path: &std::path::Path,
    kind: BrowserKind,
    clone_root: Option<&std::path::Path>,
) -> bool {
    let executable = match kind {
        BrowserKind::Firefox => "firefox",
        BrowserKind::Chrome => "Google Chrome",
        BrowserKind::Chromium => "Chromium",
        BrowserKind::Edge => "Microsoft Edge",
        BrowserKind::Brave => "Brave Browser",
        BrowserKind::Opera if path.file_name().is_some_and(|name| name == "Opera GX") => "Opera GX",
        BrowserKind::Opera => "Opera",
        BrowserKind::Safari => return false,
    };
    let (app_name, bundle_id) = if kind == BrowserKind::Opera && executable == "Opera GX" {
        ("Opera GX", "com.operasoftware.OperaGX")
    } else {
        (kind.macos_app_name(), kind.macos_bundle_id())
    };
    if !path.is_absolute()
        || path
            .to_str()
            .is_none_or(|path| path.split('/').any(|part| part == "." || part == ".."))
    {
        return false;
    }
    // Installed app executables and OS code-sign clones are separate exact
    // routes. A clone may never be recognized by a broad app-name substring.
    let path = normalize_macos_var_path(path);
    let root = clone_root
        .filter(|root| root.is_absolute())
        .map(normalize_macos_var_path);
    let relative = root.as_ref().and_then(|root| path.strip_prefix(root).ok());
    let Some(relative) = relative else {
        return path.ends_with(format!("{app_name}.app/Contents/MacOS/{executable}"));
    };
    let components: Vec<_> = relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(component) => component.to_str(),
            _ => None,
        })
        .collect();
    if components.len() != 6 {
        return false;
    }
    let namespace = format!("{bundle_id}.code_sign_clone");
    let app = format!("{app_name}.app.bundle");
    components[0] == namespace
        && components[1]
            .strip_prefix("code_sign_clone.")
            .is_some_and(|nonce| {
                !nonce.is_empty()
                    && nonce
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric())
            })
        && components[2] == app
        && components[3] == "Contents"
        && components[4] == "MacOS"
        && components[5] == executable
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn native_host_entry_matches_process_evidence(
    entry: &RegisteredBridgeHost,
    kind: BrowserKind,
    host_executable: &std::path::Path,
    expected_host: &std::path::Path,
    parent_executable: &std::path::Path,
    same_user: bool,
) -> bool {
    (8766..8776).contains(&entry.port)
        && entry.port != BRIDGE_RELAY_PORT
        && entry.pid > 0
        && entry.pid <= i32::MAX as u32
        && same_user
        && host_executable.is_absolute()
        && host_executable == expected_host
        && macos_process_is_exact_browser(parent_executable, kind)
        && entry
            .process
            .as_deref()
            .is_some_and(|process| std::path::Path::new(process) == parent_executable)
        && entry.browser.as_deref().is_none_or(|browser| {
            BrowserKind::parse(browser) == Some(kind)
                || (kind == BrowserKind::Chromium
                    && BrowserKind::parse(browser) == Some(BrowserKind::Chrome))
        })
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn lsof_loopback_listeners(output: &str) -> Vec<RegisteredBridgeHost> {
    let mut pid = None;
    let mut listeners = Vec::new();
    for line in output.lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid > 0 && *pid <= i32::MAX as u32);
        } else if let (Some(pid), Some(address)) = (pid, line.strip_prefix('n'))
            && let Some(port) = address
                .strip_prefix("127.0.0.1:")
                .and_then(|port| port.parse::<u16>().ok())
            && (8766..8776).contains(&port)
            && port != BRIDGE_RELAY_PORT
        {
            listeners.push(RegisteredBridgeHost {
                port,
                pid,
                browser: None,
                process: None,
            });
        }
    }
    listeners.sort_by_key(|entry| (entry.port, entry.pid));
    listeners.dedup_by_key(|entry| (entry.port, entry.pid));
    listeners
}

#[cfg(test)]
pub(super) fn lsof_proves_loopback_listener(output: &str, pid: u32, port: u16) -> bool {
    lsof_loopback_listeners(output)
        .iter()
        .any(|entry| entry.pid == pid && entry.port == port)
}

#[cfg(target_os = "macos")]
fn bounded_lsof_output(args: &[&str]) -> Option<String> {
    let started = std::time::Instant::now();
    let output = bounded_process_output(
        std::path::Path::new("/usr/sbin/lsof"),
        args,
        LISTENER_DISCOVERY_TIMEOUT,
    );
    if output.is_none() {
        browser_diagnostic(format!(
            "listener_discovery_failed elapsed_ms={}",
            started.elapsed().as_millis()
        ));
    }
    output
}

// A real macOS lsof scan exceeded the previous 500ms budget (2.523s including
// termination), falsely marking an unchanged live host silent. Keep one bounded
// attempt, but allow normal kernel enumeration to finish under host load.
#[cfg(any(target_os = "macos", test))]
pub(super) const LISTENER_DISCOVERY_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(5);

#[cfg(any(target_os = "macos", test))]
pub(super) fn captured_listener_entry(
    output: &str,
    pid: u32,
    port: u16,
) -> Option<RegisteredBridgeHost> {
    lsof_loopback_listeners(output)
        .into_iter()
        .find(|entry| entry.pid == pid && entry.port == port)
}

#[cfg(target_os = "macos")]
pub(super) fn reattest_captured_endpoint(
    kind: BrowserKind,
    expected: &NativeHostEndpoint,
) -> Option<NativeHostEndpoint> {
    let pid = expected.entry.pid.to_string();
    let port = format!("-iTCP:{}", expected.entry.port);
    let output = bounded_lsof_output(&["-nP", "-a", "-p", &pid, &port, "-sTCP:LISTEN", "-Fpn"])?;
    let entry = captured_listener_entry(&output, expected.entry.pid, expected.entry.port)?;
    let actual = attest_listener_entry(kind, entry)?;
    (actual == *expected).then_some(actual)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn reattest_captured_endpoint(
    _kind: BrowserKind,
    _expected: &NativeHostEndpoint,
) -> Option<NativeHostEndpoint> {
    None
}

pub(super) fn endpoint_probe_identity(
    endpoint: Option<&NativeHostEndpoint>,
) -> Option<(u32, u16, u32, u64, u64)> {
    #[cfg(any(target_os = "macos", test))]
    return endpoint.map(|endpoint| {
        (
            endpoint.entry.pid,
            endpoint.entry.port,
            endpoint.parent_pid,
            endpoint.host_started.0,
            endpoint.host_started.1,
        )
    });
    #[cfg(not(any(target_os = "macos", test)))]
    {
        let _ = endpoint;
        None
    }
}

#[cfg(target_os = "macos")]
fn macos_process_path(pid: u32) -> Option<PathBuf> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    let mut buffer = [0_u8; 4096];
    // SAFETY: proc_pidpath writes at most the supplied writable buffer size.
    let length =
        unsafe { libc::proc_pidpath(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return None;
    }
    let nul = buffer.iter().position(|byte| *byte == 0)?;
    let path = std::str::from_utf8(&buffer[..nul]).ok()?;
    Some(PathBuf::from(path))
}

#[cfg(target_os = "macos")]
fn macos_process_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>();
    // SAFETY: proc_pidinfo receives a writable buffer of the exact struct size.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size as i32,
        )
    };
    if written != size as i32 {
        return None;
    }
    // SAFETY: the full struct was initialized successfully by proc_pidinfo.
    Some(unsafe { info.assume_init() })
}

#[cfg(target_os = "macos")]
pub(super) fn attested_native_host_endpoint(kind: BrowserKind) -> Option<NativeHostEndpoint> {
    // v0.10.1 can overwrite another host's registry entry with the default port
    // after binding a different port. Kernel listener ownership is authoritative,
    // so missing or corrupt registry files cannot hide a correctly running host.
    let output = bounded_lsof_output(&["-nP", "-iTCP:8766-8775", "-sTCP:LISTEN", "-Fpn"])?;
    let entries = lsof_loopback_listeners(&output);
    let listener_count = entries.len();
    let mut rejected = 0;
    for entry in entries {
        let Some(endpoint) = attest_listener_entry(kind, entry) else {
            rejected += 1;
            continue;
        };
        return Some(endpoint);
    }
    browser_diagnostic(format!(
        "endpoint_attestation_rejected browser={kind:?} listeners={listener_count} rejected={rejected}"
    ));
    None
}

#[cfg(target_os = "macos")]
fn attest_listener_entry(
    kind: BrowserKind,
    mut entry: RegisteredBridgeHost,
) -> Option<NativeHostEndpoint> {
    let expected_host = std::fs::canonicalize(host_binary_path()).ok()?;
    let info = macos_process_info(entry.pid)?;
    let host = std::fs::canonicalize(macos_process_path(entry.pid)?).ok()?;
    let parent = macos_process_path(info.pbi_ppid)?;
    entry.process = Some(parent.to_string_lossy().into_owned());
    let same_user = info.pbi_uid == jcode_sys::getuid();
    if !native_host_entry_matches_process_evidence(
        &entry,
        kind,
        &host,
        &expected_host,
        &parent,
        same_user,
    ) {
        return None;
    }
    Some(NativeHostEndpoint {
        entry,
        host_executable: host,
        parent_executable: parent,
        parent_pid: info.pbi_ppid,
        host_started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn attested_native_host_endpoint(_kind: BrowserKind) -> Option<NativeHostEndpoint> {
    None
}

/// Exact native-host process evidence, not a requested-browser inference.
#[cfg(target_os = "macos")]
pub fn native_host_identity_evidence(kind: BrowserKind) -> Option<serde_json::Value> {
    let endpoint = attested_native_host_endpoint(kind)?;
    Some(
        serde_json::json!({"source":"native_host_process","port":endpoint.entry.port,"host_pid":endpoint.entry.pid,"parent_pid":endpoint.parent_pid,"host_executable":endpoint.host_executable,"parent_executable":endpoint.parent_executable}),
    )
}

#[cfg(not(target_os = "macos"))]
pub fn native_host_identity_evidence(_kind: BrowserKind) -> Option<serde_json::Value> {
    None
}

#[cfg(target_os = "macos")]
pub(super) fn macos_native_host_temp_dir() -> &'static std::path::Path {
    static DIRECTORY: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let mut buffer = [0_u8; 4096];
        // SAFETY: the buffer is writable for exactly the size supplied. confstr
        // reports the required size including its terminating NUL. No environment
        // mutation or subprocess is needed, and allocation/probing are bounded.
        let length = unsafe {
            libc::confstr(
                libc::_CS_DARWIN_USER_TEMP_DIR,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        parse_macos_temp_directory(&buffer, length).unwrap_or_else(|| PathBuf::from("/tmp"))
    });
    &DIRECTORY
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_macos_temp_directory(buffer: &[u8], length: usize) -> Option<PathBuf> {
    if length <= 1 || length > buffer.len() {
        return None;
    }
    let value = std::ffi::CStr::from_bytes_with_nul(&buffer[..length])
        .ok()?
        .to_str()
        .ok()?;
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}
