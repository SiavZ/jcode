// Purpose: Serve a fixed sequence of Messages responses and capture request headers and JSON bodies on a loopback socket.
// Invariants: Read the complete Content-Length before replying and return requests to the test in acceptance order.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/tenant_native_tests/wire.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/tenant_native_tests/wire.rs
// └── crates/jcode-provider-anthropic-runtime/src/tenant_native_tests.rs
use serde_json::Value;
use std::io::{Read, Write};
use std::time::Duration;

pub(super) fn mock<const N: usize>(
    responses: [(&'static str, &'static str); N],
) -> (String, std::thread::JoinHandle<[(String, Value); N]>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1/messages", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        responses.map(|(status, response)| serve(&listener, status, response))
    });
    (endpoint, server)
}

fn serve(listener: &std::net::TcpListener, status: &str, response: &str) -> (String, Value) {
    let (mut socket, _) = listener.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    let (headers, body) = loop {
        let mut chunk = [0; 8192];
        let n = socket.read(&mut chunk).unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&bytes[..end]).to_string();
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            if bytes.len() >= end + 4 + length {
                break (
                    headers,
                    serde_json::from_slice(&bytes[end + 4..end + 4 + length]).unwrap(),
                );
            }
        }
    };
    let length = response.len();
    write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{response}"
    )
    .unwrap();
    (headers.to_ascii_lowercase(), body)
}
