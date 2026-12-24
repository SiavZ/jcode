// Purpose: Serve canned model list replies on a local port and record each request.
// Invariants: The server stops after the request limit or 30 seconds.
// Outbound module/file tree:
// tests/auth_login_flow/fake_models_server.rs
// └── external: std [test]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

pub(super) struct FakeModelsServer {
    pub(super) api_base: String,
    pub(super) requests: mpsc::Receiver<String>,
    pub(super) request_count: Arc<AtomicUsize>,
}

pub(super) fn spawn_models_server(
    max_requests: usize,
    body: impl Into<String>,
    delay: Duration,
) -> FakeModelsServer {
    spawn_raw_models_server(max_requests, "200 OK", body, delay)
}

pub(super) fn spawn_raw_models_server(
    max_requests: usize,
    status: impl Into<String>,
    body: impl Into<String>,
    delay: Duration,
) -> FakeModelsServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake provider server");
    listener
        .set_nonblocking(true)
        .expect("set fake server nonblocking");
    let addr = listener.local_addr().expect("fake provider addr");
    let (request_tx, request_rx) = mpsc::channel();
    let request_count = Arc::new(AtomicUsize::new(0));
    let request_count_thread = Arc::clone(&request_count);
    let body = body.into();
    let status = status.into();

    std::thread::spawn(move || {
        // Only a safety stop. A loaded CI machine can need more than two seconds.
        let deadline = Instant::now() + Duration::from_secs(30);
        while request_count_thread.load(Ordering::SeqCst) < max_requests
            && Instant::now() < deadline
        {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // Accepted sockets can inherit nonblocking mode on macOS.
                    stream.set_nonblocking(false).expect("use blocking reads");
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .expect("set read timeout");
                    let mut request = vec![0u8; 8192];
                    let n = stream.read(&mut request).unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..n]).into_owned();
                    request_count_thread.fetch_add(1, Ordering::SeqCst);
                    let _ = request_tx.send(request);

                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    let response = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    FakeModelsServer {
        api_base: format!("http://{addr}/v1"),
        requests: request_rx,
        request_count,
    }
}
