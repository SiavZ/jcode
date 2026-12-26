// Purpose: Read terminal, WSL, CPU load and memory observations on supported platforms.
// Invariants: Represent unavailable measurements as unknown and preserve platform-specific units.
// Outbound module/file tree:
// crates/jcode-app-core/src/perf/platform.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/perf/platform.rs
// └── crates/jcode-app-core/src/perf.rs
pub(super) fn detect_wsl() -> bool {
    jcode_env::var("WSL_DISTRO_NAME").is_ok() || jcode_env::var("WSLENV").is_ok() || kernel_is_wsl()
}

#[cfg(target_os = "linux")]
fn kernel_is_wsl() -> bool {
    std::fs::read_to_string("/proc/version").is_ok_and(|version| {
        let lower = version.to_ascii_lowercase();
        lower.contains("microsoft") || lower.contains("wsl")
    })
}

#[cfg(not(target_os = "linux"))]
fn kernel_is_wsl() -> bool {
    false
}

pub(super) fn detect_terminal() -> String {
    if jcode_env::var("WT_SESSION").is_ok() {
        return "windows-terminal".to_string();
    }
    if jcode_env::var("WEZTERM_EXECUTABLE").is_ok() || jcode_env::var("WEZTERM_PANE").is_ok() {
        return "wezterm".to_string();
    }
    if jcode_env::var("KITTY_PID").is_ok() {
        return "kitty".to_string();
    }
    if jcode_env::var("GHOSTTY_RESOURCES_DIR").is_ok() {
        return "ghostty".to_string();
    }
    if jcode_env::var("ALACRITTY_WINDOW_ID").is_ok() {
        return "alacritty".to_string();
    }
    if let Ok(tp) = jcode_env::var("TERM_PROGRAM") {
        return tp.to_lowercase();
    }
    "unknown".to_string()
}

#[cfg(target_os = "linux")]
pub(super) fn detect_load() -> (Option<f64>, Option<usize>) {
    let load = std::fs::read_to_string("/proc/loadavg").ok().and_then(|s| {
        s.split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
    });

    let cpus = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .map(|s| s.matches("processor\t:").count())
        .filter(|&c| c > 0)
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()));

    (load, cpus)
}

#[cfg(target_os = "macos")]
pub(super) fn detect_load() -> (Option<f64>, Option<usize>) {
    let load = jcode_sys::loadavg_1m();
    let cpus = std::thread::available_parallelism().ok().map(|n| n.get());
    (load, cpus)
}

#[cfg(windows)]
pub(super) fn detect_load() -> (Option<f64>, Option<usize>) {
    let cpus = std::thread::available_parallelism().ok().map(|n| n.get());
    (None, cpus)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn detect_load() -> (Option<f64>, Option<usize>) {
    let cpus = std::thread::available_parallelism().ok().map(|n| n.get());
    (None, cpus)
}

#[cfg(target_os = "linux")]
pub(super) fn detect_memory() -> (Option<u64>, Option<u64>) {
    let contents = match std::fs::read_to_string("/proc/meminfo") {
        Ok(c) => c,
        Err(_) => return (None, None),
    };

    let mut total_kb: Option<u64> = None;
    let mut available_kb: Option<u64> = None;

    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_meminfo_kb(rest);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = parse_meminfo_kb(rest);
        }
        if total_kb.is_some() && available_kb.is_some() {
            break;
        }
    }

    (available_kb.map(|k| k / 1024), total_kb.map(|k| k / 1024))
}

#[cfg(target_os = "linux")]
fn parse_meminfo_kb(s: &str) -> Option<u64> {
    s.split_whitespace().next()?.parse().ok()
}

#[cfg(windows)]
pub(super) fn detect_memory() -> (Option<u64>, Option<u64>) {
    use std::mem;

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lpBuffer: *mut MemoryStatusEx) -> i32;
    }

    let mut status: MemoryStatusEx = unsafe { mem::zeroed() };
    status.dw_length = mem::size_of::<MemoryStatusEx>() as u32;

    let ret = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ret != 0 {
        let total_mb = status.ull_total_phys / (1024 * 1024);
        let avail_mb = status.ull_avail_phys / (1024 * 1024);
        (Some(avail_mb), Some(total_mb))
    } else {
        (None, None)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn detect_memory() -> (Option<u64>, Option<u64>) {
    let total = match jcode_sys::sysctl_u64(c"hw.memsize") {
        Ok(size) => Some(size / (1024 * 1024)),
        Err(error) => {
            crate::logging::debug(&format!("Memory-size probe unavailable: {error}"));
            None
        }
    };

    // macOS doesn't have a simple "available" metric like Linux's MemAvailable.
    // vm_stat gives pages free + inactive but parsing it adds complexity.
    // For tier detection, total memory is sufficient on macOS.
    (None, total)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn detect_memory() -> (Option<u64>, Option<u64>) {
    (None, None)
}
