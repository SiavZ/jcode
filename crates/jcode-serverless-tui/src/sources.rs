//! Purpose: Read configured admin credentials and fetch gateway status and AWS host details.
//! Invariants: Missing token files are optional. Transport and gateway failures remain visible to the caller.
//! Outbound module/file tree:
//! crates/jcode-serverless-tui/src/sources.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── external: anyhow [runtime]
//! ├── external: aws [runtime]
//! ├── external: curl [runtime]
//! ├── external: serde_json [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless-tui/src/sources.rs
//! ├── crates/jcode-serverless-tui/src/cost.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/runtime.rs
//! ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
//! └── crates/jcode-serverless-tui/src/transcript.rs
use super::*;

#[derive(Debug, Clone)]
pub struct AwsHostStatus {
    pub region: String,
    pub state: String,
    pub instance_id: Option<String>,
    pub name: Option<String>,
    pub instance_type: Option<String>,
    pub public_ip: Option<String>,
    pub az: Option<String>,
    pub detail: String,
}

pub fn fetch_aws_host() -> AwsHostStatus {
    let configured_region = jcode_env::command("aws")
        .args(["configure", "get", "region"])
        .output();
    let region = match configured_region {
        Ok(output) if output.status.success() => match String::from_utf8(output.stdout) {
            Ok(region) if !region.trim().is_empty() => region.trim().to_string(),
            Ok(_) => "us-east-1".to_string(),
            Err(error) => {
                eprintln!("invalid AWS region output, using us-east-1: {error}");
                "us-east-1".to_string()
            }
        },
        Ok(output) => {
            eprintln!(
                "AWS region lookup failed ({}), using us-east-1",
                output.status
            );
            "us-east-1".to_string()
        }
        Err(error) => {
            eprintln!("AWS region lookup unavailable, using us-east-1: {error}");
            "us-east-1".to_string()
        }
    };

    let region = ["AWS_REGION", "AWS_DEFAULT_REGION"]
        .into_iter()
        .filter_map(|key| match jcode_env::var(key) {
            Ok(region) => Some(region),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                eprintln!("Ignoring non-Unicode {key} region override");
                None
            }
        })
        .find(|v| !v.trim().is_empty())
        .unwrap_or(region);
    let out = match jcode_env::command("aws")
        .args([
            "ec2",
            "describe-instances",
            "--region",
            &region,
            "--output",
            "json",
        ])
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        Ok(o) => {
            return AwsHostStatus {
                region,
                state: "error".to_string(),
                instance_id: None,
                name: None,
                instance_type: None,
                public_ip: None,
                az: None,
                detail: String::from_utf8_lossy(&o.stderr).trim().to_string(),
            };
        }
        Err(e) => {
            return AwsHostStatus {
                region,
                state: "error".to_string(),
                instance_id: None,
                name: None,
                instance_type: None,
                public_ip: None,
                az: None,
                detail: format!("aws cli error: {e}"),
            };
        }
    };

    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out)
        && let Some(reservations) = v["Reservations"].as_array()
    {
        for res in reservations {
            if let Some(instances) = res["Instances"].as_array() {
                for inst in instances {
                    let mut name = String::new();
                    if let Some(tags) = inst["Tags"].as_array() {
                        for t in tags {
                            if t["Key"].as_str() == Some("Name") {
                                name = t["Value"].as_str().unwrap_or("").to_string();
                            }
                        }
                    }
                    let lower = name.to_ascii_lowercase();
                    if lower.starts_with("runtime-")
                        || lower.contains("serverless")
                        || lower.contains("jcode-runtime")
                    {
                        return AwsHostStatus {
                            region,
                            state: inst["State"]["Name"]
                                .as_str()
                                .unwrap_or("unknown")
                                .to_string(),
                            instance_id: inst["InstanceId"].as_str().map(String::from),
                            name: Some(name),
                            instance_type: inst["InstanceType"].as_str().map(String::from),
                            public_ip: inst["PublicIpAddress"].as_str().map(String::from),
                            az: inst["Placement"]["AvailabilityZone"]
                                .as_str()
                                .map(String::from),
                            detail: "Matched EC2 host".to_string(),
                        };
                    }
                }
            }
        }
    }

    AwsHostStatus {
        region: region.clone(),
        state: "not_provisioned".to_string(),
        instance_id: None,
        name: None,
        instance_type: None,
        public_ip: None,
        az: None,
        detail: format!("No EC2 instance named *serverless* or *jcode-runtime* in {region} yet"),
    }
}

pub fn load_admin_token() -> Result<Option<String>> {
    match jcode_env::var("JCODE_ADMIN_TOKEN") {
        Ok(tok) if !tok.trim().is_empty() => return Ok(Some(tok.trim().to_string())),
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(error) => return Err(error).context("read JCODE_ADMIN_TOKEN"),
    }
    let Some(home) = jcode_env::var_os("HOME") else {
        return Ok(None);
    };
    let env_path = std::path::PathBuf::from(home).join(".config/jcode/serverless-admin.env");
    let raw = match std::fs::read_to_string(&env_path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("read {}", env_path.display())),
    };
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("JCODE_ADMIN_TOKEN=") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Ok(Some(val.to_string()));
            }
        }
    }
    Ok(None)
}

pub fn fetch_status(gateway_url: &str, admin_token: Option<&str>) -> Result<GatewayStatusSnapshot> {
    let body = admin_get(gateway_url, admin_token, "/v1/admin/status", 2)?;
    Ok(serde_json::from_slice(&body)?)
}

/// GET an admin endpoint over https (via curl) or plain http (local gateway).
pub fn admin_get(
    gateway_url: &str,
    admin_token: Option<&str>,
    path: &str,
    timeout_s: u64,
) -> Result<Vec<u8>> {
    if gateway_url.starts_with("https://") {
        let url = format!("{}{path}", gateway_url.trim_end_matches('/'));
        let mut cmd = jcode_env::command("curl");
        cmd.args([
            "-sksS",
            "--fail-with-body",
            "--max-time",
            &timeout_s.to_string(),
        ]);
        if let Some(tok) = admin_token {
            cmd.args([
                "-H",
                &format!("{}: {tok}", jcode_serverless::gateway::ADMIN_TOKEN_HEADER),
            ]);
        }
        cmd.arg(&url);
        let out = cmd.output()?;
        if !out.status.success() {
            let mut err = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if err.is_empty() {
                err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            }
            anyhow::bail!(
                "{}",
                if err.is_empty() {
                    "https request failed".to_string()
                } else {
                    err
                }
            );
        }
        return Ok(out.stdout);
    }

    let addr = gateway_url
        .strip_prefix("http://")
        .unwrap_or(gateway_url)
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout_s)))?;
    stream.set_write_timeout(Some(Duration::from_secs(timeout_s)))?;
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n");
    if let Some(tok) = admin_token {
        req.push_str(&format!(
            "{}: {tok}\r\n",
            jcode_serverless::gateway::ADMIN_TOKEN_HEADER
        ));
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes())?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("malformed HTTP response"))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let body = raw[split + 4..].to_vec();
    if !head.starts_with("HTTP/1.1 200") {
        let status = head.lines().next().unwrap_or("error");
        let detail = String::from_utf8_lossy(&body);
        anyhow::bail!("gateway returned {status} {}", detail.trim());
    }
    Ok(body)
}
