// Purpose: Describe time, platform, build, working directory, hardware and Git state at session creation.
// Invariants: Fall back to UTC on local clock failure and share the short-lived Git probe only for the matching working directory.
// Outbound module/file tree:
// crates/jcode-base/src/prompt/session.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: git [runtime]
// └── external: lspci [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/prompt/session.rs
// ├── crates/jcode-base/src/prompt.rs
// └── crates/jcode-base/src/prompt_tests.rs
use super::sections::is_desktop_working_dir;
use std::path::{Path, PathBuf};

/// First line of the session context.
pub const SESSION_CONTEXT_HEADING: &str = "# Session Context";

/// Session context for providers that keep their own system prompt
/// (`Provider::uses_own_system_prompt`). They only need the working directory.
pub fn own_prompt_session_context(working_dir: &str) -> String {
    format!("{SESSION_CONTEXT_HEADING}\nWorking directory: {working_dir}")
}

/// Build immutable session context captured once per session.
pub fn build_session_context(working_dir: Option<&Path>) -> String {
    let mut lines = vec![SESSION_CONTEXT_HEADING.to_string()];

    if is_desktop_working_dir(working_dir) {
        lines.push("Self-development mode: desktop".to_string());
    }

    lines.extend(session_datetime_lines());
    lines.push(format!("OS: {}", std::env::consts::OS));
    lines.push(format!("Architecture: {}", std::env::consts::ARCH));
    lines.push(format!(
        "Jcode version: {} ({})",
        jcode_build_meta::version(),
        jcode_build_meta::git_hash()
    ));

    if let Some(hardware) = hardware_context() {
        lines.push(hardware);
    }

    let cwd = working_dir.map(Path::to_path_buf);
    if let Some(cwd) = cwd.as_deref() {
        lines.push(format!("Working directory: {}", cwd.display()));
        if let Some(git_info) = get_git_info(Some(cwd)) {
            lines.push(git_info);
        }
    }

    lines.join("\n")
}

fn session_datetime_lines() -> [String; 3] {
    std::panic::catch_unwind(|| format_session_datetime(chrono::Local::now()))
        .unwrap_or_else(|_| format_session_datetime(chrono::Utc::now()))
}

pub(super) fn format_session_datetime<Tz>(now: chrono::DateTime<Tz>) -> [String; 3]
where
    Tz: chrono::TimeZone,
    Tz::Offset: std::fmt::Display,
{
    [
        format!("Date: {}", now.format("%Y-%m-%d")),
        format!("Time: {}", now.format("%H:%M:%S")),
        format!("Timezone: {}", now.format("%Z")),
    ]
}

/// Get git branch and status summary
///
/// Every connecting client builds a session context, and a reload reconnects
/// dozens at once, each forking three `git` processes for usually the same
/// repo (avg 0.8s, up to 2.4s under that storm). Share one probe per
/// directory across concurrent callers and reuse it briefly. The TTL is short
/// enough that a genuinely new session still sees current status.
fn get_git_info(working_dir: Option<&Path>) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};
    use std::time::{Duration, Instant};

    const TTL: Duration = Duration::from_secs(3);
    type Slot = Arc<Mutex<Option<(Instant, Option<String>)>>>;
    static CACHE: LazyLock<Mutex<HashMap<Option<std::path::PathBuf>, Slot>>> =
        LazyLock::new(Default::default);

    let key = working_dir.map(Path::to_path_buf);
    let slot = match CACHE.lock() {
        Ok(mut cache) => cache.entry(key).or_default().clone(),
        Err(_) => return get_git_info_uncached(working_dir),
    };
    // Holding the per-directory lock while probing makes concurrent callers
    // for the same repo wait for one result instead of forking their own.
    let mut entry = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, info)) = entry.as_ref()
        && at.elapsed() < TTL
    {
        return info.clone();
    }
    let info = get_git_info_uncached(working_dir);
    *entry = Some((Instant::now(), info.clone()));
    info
}

fn get_git_info_uncached(working_dir: Option<&Path>) -> Option<String> {
    let mut command = jcode_env::command("git");
    if let Some(dir) = working_dir {
        command.current_dir(dir);
    }
    // Check if we're in a git repo
    let in_repo = command
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|o| o.status.success());

    if !in_repo {
        return None;
    }

    let mut info = vec!["Git:".to_string()];

    // Current branch
    let mut branch_command = jcode_env::command("git");
    if let Some(dir) = working_dir {
        branch_command.current_dir(dir);
    }
    if let Ok(output) = branch_command.args(["branch", "--show-current"]).output()
        && output.status.success()
    {
        let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !branch.is_empty() {
            info.push(format!("  Branch: {}", branch));
        }
    }

    // Short status (modified files count)
    let mut status_command = jcode_env::command("git");
    if let Some(dir) = working_dir {
        status_command.current_dir(dir);
    }
    if let Ok(output) = status_command.args(["status", "--porcelain"]).output()
        && output.status.success()
    {
        let status = String::from_utf8_lossy(&output.stdout);
        let modified: Vec<&str> = status.lines().take(5).collect();
        if !modified.is_empty() {
            info.push(format!("  Modified: {} files", status.lines().count()));
            for file in modified {
                info.push(format!("    {}", file));
            }
            if status.lines().count() > 5 {
                info.push("    ...".to_string());
            }
        }
    }

    if info.len() > 1 {
        Some(info.join("\n"))
    } else {
        None
    }
}

fn hardware_context() -> Option<String> {
    // Hardware never changes for the life of the process, but this used to be
    // rebuilt for every session create/attach, forking `lspci` each time. On a
    // busy shared server that meant one subprocess per client connection.
    static HARDWARE_CONTEXT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HARDWARE_CONTEXT
        .get_or_init(hardware_context_uncached)
        .clone()
}

fn hardware_context_uncached() -> Option<String> {
    let mut lines = Vec::new();

    if let Some(machine) = machine_model() {
        lines.push(format!("  Machine: {}", machine));
    }
    if let Some(cpu) = cpu_model() {
        lines.push(format!("  CPU: {}", cpu));
    }
    if let Some(gpu) = gpu_summary() {
        lines.push(format!("  GPU: {}", gpu));
    }
    if let Some(memory) = memory_summary() {
        lines.push(format!("  Memory: {}", memory));
    }

    if lines.is_empty() {
        None
    } else {
        let mut out = vec!["Hardware:".to_string()];
        out.extend(lines);
        Some(out.join("\n"))
    }
}

fn read_trimmed_file(path: impl Into<PathBuf>) -> Option<String> {
    let Ok(value) = std::fs::read_to_string(path.into()) else {
        return None;
    };
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn machine_model() -> Option<String> {
    let vendor = read_trimmed_file("/sys/devices/virtual/dmi/id/sys_vendor");
    let product = read_trimmed_file("/sys/devices/virtual/dmi/id/product_name");
    match (vendor, product) {
        (Some(vendor), Some(product)) if product.contains(&vendor) => Some(product),
        (Some(vendor), Some(product)) => Some(format!("{} {}", vendor, product)),
        (None, Some(product)) => Some(product),
        (Some(vendor), None) => Some(vendor),
        (None, None) => None,
    }
}

fn cpu_model() -> Option<String> {
    let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") else {
        return None;
    };
    cpuinfo.lines().find_map(|line| {
        let (_, value) = line.split_once(':')?;
        if line.trim_start().starts_with("model name") {
            let value = value.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        } else {
            None
        }
    })
}

fn memory_summary() -> Option<String> {
    let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") else {
        return None;
    };
    let kb = meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?.trim();
        let Ok(kb) = rest.split_whitespace().next()?.parse::<u64>() else {
            return None;
        };
        Some(kb)
    })?;
    let gib = kb as f64 / 1024.0 / 1024.0;
    Some(format!("{:.1} GiB", gib))
}

fn gpu_summary() -> Option<String> {
    let Ok(output) = jcode_env::command("lspci").output() else {
        return None;
    };
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut gpus: Vec<String> = text
        .lines()
        .filter(|line| {
            line.contains(" VGA compatible controller")
                || line.contains(" 3D controller")
                || line.contains(" Display controller")
        })
        .filter_map(|line| {
            line.split_once(':')
                .map(|(_, rest)| rest.trim().to_string())
        })
        .collect();
    gpus.dedup();
    if gpus.is_empty() {
        None
    } else {
        Some(gpus.join("; "))
    }
}
