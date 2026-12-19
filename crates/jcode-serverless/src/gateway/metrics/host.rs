// Purpose: Sample runtime sockets, aggregate CPU, memory, filesystem space and process RSS for gateway status.
// Invariants: Compute CPU from nonzero sample deltas and tolerate unavailable host commands or procfs data.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/disk.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── external: Linux procfs [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: ss, ps, df [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/hardware.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// └── crates/jcode-serverless/src/gateway/turns_tests.rs
use crate::gateway::DiskProfile;
use crate::gateway::{SystemTime, UNIX_EPOCH};
use anyhow::{Context, Result};

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct MemoryProfile {
    pub gateway_rss_mb: u64,
    pub auth_proxy_rss_mb: u64,
    pub caddy_rss_mb: u64,
    pub session_data_kb: u64,
    pub other_rss_mb: u64,
}

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct HostResources {
    pub cpu_pct: u8,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub disk_used_gb: f64,
    pub disk_total_gb: f64,
    pub load_1m: f64,
    #[serde(default)]
    pub memory_profile: Option<MemoryProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_profile: Option<DiskProfile>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct ConnectedClientSnapshot {
    pub id: String,
    pub kind: String,
    pub tenant_id: String,
    pub session_id: String,
    pub detail: String,
}

pub(super) fn sample_runtime_socket_clients() -> Vec<ConnectedClientSnapshot> {
    let mut out = Vec::new();
    let Ok(output) = jcode_env::command("ss").args(["-xp"]).output() else {
        return out;
    };
    if !output.status.success() {
        return out;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut idx = 0usize;
    for line in text.lines() {
        if line.contains("ESTAB") && line.contains("jcode-runtime-") {
            idx += 1;
            let sock = line
                .split_whitespace()
                .find(|tok| tok.contains("jcode-runtime-"))
                .unwrap_or("/tmp/jcode-runtime-1.sock");
            let peer_id = line.split_whitespace().nth(5).unwrap_or("-");
            out.push(ConnectedClientSnapshot {
                id: format!("client-{idx}"),
                kind: "tui-client".to_string(),
                tenant_id: "jeremy".to_string(),
                session_id: format!("sock:{peer_id}"),
                detail: sock.to_string(),
            });
        }
    }
    out
}

pub(super) fn read_cpu_times() -> Option<(u64, u64)> {
    match read_cpu_times_result() {
        Ok(times) => Some(times),
        Err(error) => {
            crate::gateway::oplog::log(format!("gateway CPU telemetry unavailable: {error:#}"));
            None
        }
    }
}

fn read_cpu_times_result() -> Result<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat")?;
    let line = stat.lines().next().context("missing aggregate CPU row")?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    anyhow::ensure!(nums.len() >= 4, "incomplete aggregate CPU row");
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    let total: u64 = nums.iter().sum();
    Ok((idle, total))
}

fn sample_memory_profile(storage_root: &std::path::Path, mem_used_mb: u64) -> MemoryProfile {
    let mut prof = MemoryProfile::default();

    if let Ok(out) = jcode_env::command("ps")
        .args(["-eo", "comm=,rss="])
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let Some(comm) = parts.next() else { continue };
            let Some(rss) = parts.next() else { continue };
            let rss_kb: u64 = match rss.parse() {
                Ok(value) => value,
                Err(error) => {
                    crate::gateway::oplog::log(format!(
                        "gateway invalid RSS sample for {comm}: {error}"
                    ));
                    continue;
                }
            };
            let rss_mb = rss_kb / 1024;
            if comm == "jcode" || comm.starts_with("jcode-serverles") {
                prof.gateway_rss_mb += rss_mb;
            } else if comm.starts_with("jcode-auth-prox") {
                prof.auth_proxy_rss_mb += rss_mb;
            } else if comm == "caddy" {
                prof.caddy_rss_mb += rss_mb;
            }
        }
    }

    // Sum persisted tenant session files under storage_root.
    let mut total_bytes = 0u64;
    if let Ok(tenants) = std::fs::read_dir(storage_root.join("tenants")) {
        for entry in tenants.flatten() {
            if let Ok(files) = std::fs::read_dir(entry.path().join("sessions")) {
                for f in files.flatten() {
                    if let Ok(meta) = f.metadata() {
                        total_bytes += meta.len();
                    }
                }
            }
        }
    }
    prof.session_data_kb = total_bytes / 1024;
    let accounted = prof.gateway_rss_mb + prof.auth_proxy_rss_mb + prof.caddy_rss_mb;
    prof.other_rss_mb = mem_used_mb.saturating_sub(accounted);
    prof
}

pub(super) fn sample_host_resources(
    prev_cpu: &mut Option<(u64, u64)>,
    storage_root: &std::path::Path,
) -> HostResources {
    let mut res = HostResources::default();

    if let Some((idle, total)) = read_cpu_times() {
        if let Some((prev_idle, prev_total)) = *prev_cpu {
            let d_total = total.saturating_sub(prev_total);
            let d_idle = idle.saturating_sub(prev_idle);
            if d_total > 0 {
                let busy = d_total.saturating_sub(d_idle);
                res.cpu_pct = ((busy * 100) / d_total).min(100) as u8;
            }
        }
        *prev_cpu = Some((idle, total));
    }

    if let Ok(loadavg) = std::fs::read_to_string("/proc/loadavg")
        && let Some(first) = loadavg.split_whitespace().next()
    {
        res.load_1m = first.parse().unwrap_or(0.0);
    }

    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = parse_meminfo_kb(rest, "MemTotal");
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = parse_meminfo_kb(rest, "MemAvailable");
            }
        }
        res.mem_total_mb = total_kb / 1024;
        res.mem_used_mb = total_kb.saturating_sub(avail_kb) / 1024;
    }

    if let Ok(out) = jcode_env::command("df").args(["-k", "/"]).output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
        && let Some(line) = text.lines().nth(1)
    {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 4 {
            let total_kb: f64 = cols[1].parse().unwrap_or(0.0);
            let used_kb: f64 = cols[2].parse().unwrap_or(0.0);
            res.disk_total_gb = (total_kb / (1024.0 * 1024.0) * 10.0).round() / 10.0;
            res.disk_used_gb = (used_kb / (1024.0 * 1024.0) * 10.0).round() / 10.0;
        }
    }

    res.memory_profile = Some(sample_memory_profile(storage_root, res.mem_used_mb));
    res
}

fn parse_meminfo_kb(value: &str, label: &str) -> u64 {
    match value.split_whitespace().next().unwrap_or("").parse() {
        Ok(value) => value,
        Err(error) => {
            crate::gateway::oplog::log(format!("gateway invalid {label} memory sample: {error}"));
            0
        }
    }
}

pub(in crate::gateway) fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
