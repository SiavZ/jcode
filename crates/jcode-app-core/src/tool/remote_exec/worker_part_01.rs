// Purpose: Establish a TCP or TLS gateway connection and upgrade it to a bound worker stream.
// Invariants: Validate upgrade fields, require HTTP 101 and retain buffered bytes preceding the first request.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: gateway worker transport [runtime]
// ├── external: socket2 [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio_rustls [runtime]
// ├── external: uuid [runtime]
// └── external: webpki_roots [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// └── crates/jcode-app-core/src/tool/remote_exec_tests.rs
use super::worker::{WorkerLifecycle, run_worker_bound};
use super::*;

/// Connect outbound from a local machine (even behind NAT) to a remote
/// `ServerlessGateway` at `gateway_addr` and serve workspace tools for
/// `session_id` over the upgraded TCP stream.
pub async fn connect_worker_to_gateway(
    gateway_addr: &str,
    session_id: &str,
    grant: &str,
    working_dir: Option<&std::path::Path>,
) -> Result<()> {
    connect_worker_to_gateway_ready(
        gateway_addr,
        session_id,
        grant,
        working_dir,
        uuid::Uuid::new_v4(),
        None,
    )
    .await
}

/// Like `connect_worker_to_gateway`, notifying only after upgrade and tool initialization.
/// Dropping the returned future cancels the connection and all worker-owned tasks.
pub async fn connect_worker_to_gateway_ready(
    gateway_addr: &str,
    session_id: &str,
    grant: &str,
    working_dir: Option<&std::path::Path>,
    client_env: uuid::Uuid,
    ready: Option<oneshot::Sender<()>>,
) -> Result<()> {
    connect_worker_to_gateway_controlled(
        gateway_addr,
        session_id,
        grant,
        working_dir,
        client_env,
        WorkerLifecycle {
            ready,
            ..Default::default()
        },
    )
    .await
}

pub(crate) async fn connect_worker_to_gateway_controlled(
    gateway_addr: &str,
    session_id: &str,
    grant: &str,
    working_dir: Option<&std::path::Path>,
    client_env: uuid::Uuid,
    lifecycle: WorkerLifecycle,
) -> Result<()> {
    if session_id.is_empty()
        || !session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        anyhow::bail!("invalid execution worker session id");
    }
    if grant.contains(['\r', '\n'])
        || working_dir.is_some_and(|dir| dir.to_string_lossy().contains(['\r', '\n']))
    {
        anyhow::bail!("invalid execution worker upgrade header");
    }
    let (tls, rest) = if let Some(rest) = gateway_addr.strip_prefix("https://") {
        (true, rest)
    } else {
        (
            false,
            gateway_addr.strip_prefix("http://").unwrap_or(gateway_addr),
        )
    };
    let host_port = rest.split('/').next().unwrap_or(rest).trim_end_matches('/');
    let (host, addr) = match host_port.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), host_port.to_string()),
        _ => (
            host_port.to_string(),
            format!("{host_port}:{}", if tls { 443 } else { 80 }),
        ),
    };
    let tcp = tokio::net::TcpStream::connect(&addr)
        .await
        .with_context(|| format!("could not connect to serverless gateway at {addr}"))?;
    if let Err(error) = tcp.set_nodelay(true) {
        crate::logging::warn(&format!("serverless worker: TCP_NODELAY failed: {error}"));
    }
    // Keep NAT and proxies from silently dropping an idle worker link.
    let sock = socket2::SockRef::from(&tcp);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(std::time::Duration::from_secs(30))
        .with_interval(std::time::Duration::from_secs(10));
    if let Err(error) = sock.set_tcp_keepalive(&keepalive) {
        crate::logging::debug(&format!("worker keepalive not set: {error}"));
    }
    if tls {
        let mut roots = tokio_rustls::rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut config = tokio_rustls::rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        // HTTP Upgrade only exists in HTTP/1.1.
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let name = tokio_rustls::rustls::pki_types::ServerName::try_from(host.clone())
            .context("invalid gateway host name")?;
        let stream = connector
            .connect(name, tcp)
            .await
            .with_context(|| format!("TLS handshake with {host} failed"))?;
        upgrade_and_serve_ready(
            stream,
            &host,
            session_id,
            grant,
            working_dir,
            client_env,
            lifecycle,
        )
        .await
    } else {
        upgrade_and_serve_ready(
            tcp,
            &addr,
            session_id,
            grant,
            working_dir,
            client_env,
            lifecycle,
        )
        .await
    }
}

async fn upgrade_and_serve_ready<S>(
    mut stream: S,
    host_header: &str,
    session_id: &str,
    grant: &str,
    working_dir: Option<&std::path::Path>,
    client_env: uuid::Uuid,
    lifecycle: WorkerLifecycle,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let addr = host_header;
    // Only the on-demand application worker signals readiness. The standalone
    // CLI retries on EOF, so it must never advertise idle-close support.
    let idle = if lifecycle.ready.is_some() {
        format!(",{}", jcode_serverless::gateway::CAP_IDLE_CLOSE_V1)
    } else {
        String::new()
    };
    let mut req = format!(
        "POST /v1/sessions/{session_id}/worker HTTP/1.1\r\nHost: {addr}\r\n{}: {grant}\r\n{}: {},{},{},{}{idle}\r\nUpgrade: {}\r\nConnection: Upgrade\r\n",
        jcode_serverless::auth_proxy::GRANT_HEADER,
        jcode_serverless::gateway::CAPABILITIES_HEADER,
        jcode_serverless::gateway::CAP_EXEC_WORKER_V1,
        jcode_serverless::gateway::CAP_OUTPUT_CHUNK_V1,
        jcode_serverless::gateway::CAP_PROBE_ENV_V1,
        jcode_serverless::gateway::CAP_RUN_HOOK_V1,
        jcode_serverless::gateway::WORKER_UPGRADE_PROTOCOL,
    );
    req.push_str(&format!(
        "{}: {client_env}\r\n",
        jcode_serverless::gateway::CLIENT_ENV_HEADER
    ));
    let env_name = worker_env_name();
    if let Some(name) = env_name
        .map(|n| sanitize_env_name(&n))
        .filter(|n| !n.is_empty())
    {
        req.push_str(&format!(
            "{}: {name}\r\n",
            jcode_serverless::gateway::ENV_NAME_HEADER
        ));
    }
    if let Some(dir) = working_dir {
        req.push_str(&format!(
            "{}: {}\r\n",
            jcode_serverless::gateway::WORKDIR_HEADER,
            dir.display()
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;
    stream.flush().await?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    if reader.read_line(&mut status_line).await? == 0 {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    let mut status = status_line.split_whitespace();
    let (version, code) = (status.next(), status.next());
    if (version, code) != (Some("HTTP/1.1"), Some("101")) {
        if version == Some("HTTP/1.1")
            && let Some(code) = code
            && crate::network_retry::transient_gateway_status(
                code.parse().context("invalid worker upgrade status code")?,
            )
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "gateway temporarily unavailable for worker upgrade",
            )
            .into());
        }
        anyhow::bail!("gateway rejected worker upgrade: {}", status_line.trim());
    }
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "worker upgrade ended before headers completed",
            )
            .into());
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    // Preserve protocol bytes that arrived in the same packet as the headers.
    let (read_half, write_half) = tokio::io::split(reader);
    run_worker_bound(
        read_half,
        write_half,
        false,
        Some((
            session_id.to_string(),
            working_dir.map(std::path::Path::to_path_buf),
        )),
        lifecycle,
    )
    .await
}

/// Environment name to announce: `JCODE_EXEC_ENV_NAME`, else the hostname.
pub(super) fn worker_env_name() -> Option<String> {
    let non_empty = |v: String| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    if let Ok(name) = jcode_env::var(ENV_NAME_ENV)
        && let Some(name) = non_empty(name)
    {
        return Some(name);
    }
    if let Ok(host) = std::fs::read_to_string("/etc/hostname")
        && let Some(host) = non_empty(host)
    {
        return Some(host);
    }
    jcode_env::var("HOSTNAME").map_or(None, non_empty)
}
