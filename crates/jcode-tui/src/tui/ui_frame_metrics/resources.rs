// Purpose: Sample process CPU time, memory and host load around a frame.
// Invariants: A value the platform cannot give is reported as missing, not as zero.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_frame_metrics/resources.rs
// ├── crates/jcode-sys/src/unix_io.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
use super::*;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct FrameResourceAttribution {
    pub wall_ms: f64,
    pub process_cpu_ms: Option<f64>,
    pub process_cpu_ratio: Option<f64>,
    pub process_rss_mb: Option<u64>,
    pub host_load_1m: Option<f64>,
    pub host_load_per_cpu: Option<f64>,
    pub host_cpu_count: Option<usize>,
    pub host_mem_available_mb: Option<u64>,
    pub host_mem_total_mb: Option<u64>,
    pub host_pressure: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FrameResourceStart {
    process_cpu_ticks: Option<u64>,
    ticks_per_second: Option<f64>,
}
static FRAME_RESOURCE_START: OnceLock<Mutex<Option<FrameResourceStart>>> = OnceLock::new();

fn frame_resource_start() -> &'static Mutex<Option<FrameResourceStart>> {
    FRAME_RESOURCE_START.get_or_init(|| Mutex::new(None))
}

pub(in crate::tui::ui) fn begin_frame_resource_sample() {
    let mut start = frame_resource_start()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *start = Some(FrameResourceStart {
        process_cpu_ticks: process_cpu_ticks(),
        ticks_per_second: clock_ticks_per_second(),
    });
}

pub(super) fn frame_resource_attribution(total_elapsed: Duration) -> FrameResourceAttribution {
    let start = frame_resource_start()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    let end_ticks = process_cpu_ticks();
    let tick_hz = start
        .and_then(|start| start.ticks_per_second)
        .or_else(clock_ticks_per_second);
    let process_cpu_ms = match (
        start.and_then(|start| start.process_cpu_ticks),
        end_ticks,
        tick_hz,
    ) {
        (Some(start_ticks), Some(end_ticks), Some(tick_hz)) if tick_hz > 0.0 => {
            let diff = end_ticks.saturating_sub(start_ticks) as f64;
            Some((diff / tick_hz) * 1000.0)
        }
        _ => None,
    };
    let wall_ms = duration_ms(total_elapsed);
    let process_cpu_ratio = process_cpu_ms.and_then(|cpu_ms| {
        if wall_ms > 0.0 {
            Some(cpu_ms / wall_ms)
        } else {
            None
        }
    });
    let (host_load_1m, host_cpu_count) = host_load_and_cpu_count();
    let host_load_per_cpu = match (host_load_1m, host_cpu_count) {
        (Some(load), Some(cpus)) if cpus > 0 => Some(load / cpus as f64),
        _ => None,
    };
    let (host_mem_available_mb, host_mem_total_mb) = host_memory_mb();
    let host_pressure =
        classify_host_pressure(host_load_per_cpu, host_mem_available_mb, host_mem_total_mb);

    FrameResourceAttribution {
        wall_ms,
        process_cpu_ms,
        process_cpu_ratio,
        process_rss_mb: process_rss_mb(),
        host_load_1m,
        host_load_per_cpu,
        host_cpu_count,
        host_mem_available_mb,
        host_mem_total_mb,
        host_pressure,
    }
}

fn classify_host_pressure(
    load_per_cpu: Option<f64>,
    mem_available_mb: Option<u64>,
    mem_total_mb: Option<u64>,
) -> String {
    let cpu_pressure = load_per_cpu.is_some_and(|load| load >= 1.25);
    let memory_pressure = match (mem_available_mb, mem_total_mb) {
        (Some(available), Some(total)) if total > 0 => {
            available < 1024 || (available as f64 / total as f64) < 0.08
        }
        (Some(available), None) => available < 1024,
        _ => false,
    };

    match (cpu_pressure, memory_pressure) {
        (true, true) => "cpu+memory".to_string(),
        (true, false) => "cpu".to_string(),
        (false, true) => "memory".to_string(),
        (false, false) => {
            if load_per_cpu.is_none() && mem_available_mb.is_none() {
                "unknown".to_string()
            } else {
                "none".to_string()
            }
        }
    }
}

fn host_load_and_cpu_count() -> (Option<f64>, Option<usize>) {
    let load = read_loadavg_1m();
    let cpus = std::thread::available_parallelism().ok().map(|n| n.get());
    (load, cpus)
}

#[cfg(target_os = "linux")]
fn read_loadavg_1m() -> Option<f64> {
    std::fs::read_to_string("/proc/loadavg")
        .ok()?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
}

#[cfg(not(target_os = "linux"))]
fn read_loadavg_1m() -> Option<f64> {
    None
}

#[cfg(target_os = "linux")]
fn host_memory_mb() -> (Option<u64>, Option<u64>) {
    let Ok(contents) = std::fs::read_to_string("/proc/meminfo") else {
        return (None, None);
    };
    let mut available_kb = None;
    let mut total_kb = None;
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = parse_meminfo_kb(rest);
        } else if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_meminfo_kb(rest);
        }
        if available_kb.is_some() && total_kb.is_some() {
            break;
        }
    }
    (
        available_kb.map(|kb| kb / 1024),
        total_kb.map(|kb| kb / 1024),
    )
}

#[cfg(not(target_os = "linux"))]
fn host_memory_mb() -> (Option<u64>, Option<u64>) {
    (None, None)
}

#[cfg(target_os = "linux")]
fn parse_meminfo_kb(rest: &str) -> Option<u64> {
    rest.split_whitespace().next()?.parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn process_rss_mb() -> Option<u64> {
    let contents = std::fs::read_to_string("/proc/self/status").ok()?;
    contents.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")
            .and_then(parse_meminfo_kb)
            .map(|kb| kb / 1024)
    })
}

#[cfg(not(target_os = "linux"))]
fn process_rss_mb() -> Option<u64> {
    None
}

/// Process CPU time (user + system) in microseconds. One `getrusage` syscall
/// per call instead of opening and parsing `/proc/self/stat` every frame.
#[cfg(unix)]
fn process_cpu_ticks() -> Option<u64> {
    jcode_sys::process_cpu_time()
        .ok()
        .map(|cpu| cpu.as_micros().min(u64::MAX as u128) as u64)
}

#[cfg(not(unix))]
fn process_cpu_ticks() -> Option<u64> {
    None
}

#[cfg(unix)]
fn clock_ticks_per_second() -> Option<f64> {
    // `process_cpu_ticks` reports microseconds.
    Some(1_000_000.0)
}

#[cfg(not(unix))]
fn clock_ticks_per_second() -> Option<f64> {
    None
}
