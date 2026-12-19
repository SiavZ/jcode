// Purpose: Send callback requests to new and prebound asynchronous loopback listeners.
// Invariants: Ignore wrong state or missing codes until a valid callback and surface provider errors.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth_tests/basic/callbacks.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn wait_for_callback_async_parses_code() -> Result<()> {
    let state = "test_state_abc";
    let listener = bind_callback_listener(0)?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let state_clone = state.to_string();
    let handle =
        tokio::spawn(
            async move { wait_for_callback_async_on_listener(listener, &state_clone).await },
        );

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    use tokio::io::AsyncWriteExt;
    stream
        .write_all(
            format!(
                "GET /callback?code=test_code_123&state={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
                state
            )
            .as_bytes(),
        )
        .await
        .map_err(|e| anyhow!(e))?;

    let result = handle.await.map_err(|e| anyhow!(e))?;
    assert!(result.is_ok());
    assert_eq!(result?, "test_code_123");
    Ok(())
}

#[tokio::test]
async fn wait_for_callback_async_on_prebound_listener_parses_code() -> Result<()> {
    let state = "test_state_prebound";
    let listener = bind_callback_listener(0)?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let state_clone = state.to_string();
    let handle =
        tokio::spawn(
            async move { wait_for_callback_async_on_listener(listener, &state_clone).await },
        );

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    use tokio::io::AsyncWriteExt;
    stream
        .write_all(
            format!(
                "GET /callback?code=prebound_code&state={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
                state
            )
            .as_bytes(),
        )
        .await
        .map_err(|e| anyhow!(e))?;

    let result = handle.await.map_err(|e| anyhow!(e))?;
    assert!(result.is_ok());
    assert_eq!(result?, "prebound_code");
    Ok(())
}

#[tokio::test]
async fn wait_for_callback_async_ignores_wrong_state_until_valid_callback() -> Result<()> {
    let listener = bind_callback_listener(0)?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let handle = tokio::spawn(async move {
        wait_for_callback_async_on_listener(listener, "expected_state").await
    });

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    use tokio::io::AsyncWriteExt;
    stream
        .write_all(
            b"GET /callback?code=code123&state=wrong_state HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await
        .map_err(|e| anyhow!(e))?;
    drop(stream);

    let mut valid_stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    valid_stream
        .write_all(
            b"GET /callback?code=code123&state=expected_state HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await
        .map_err(|e| anyhow!(e))?;

    let result = handle.await.map_err(|e| anyhow!(e))?;
    assert!(result.is_ok());
    assert_eq!(result?, "code123");
    Ok(())
}

#[tokio::test]
async fn wait_for_callback_async_ignores_missing_code_until_valid_callback() -> Result<()> {
    let listener = bind_callback_listener(0)?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let handle =
        tokio::spawn(
            async move { wait_for_callback_async_on_listener(listener, "state123").await },
        );

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    use tokio::io::AsyncWriteExt;
    stream
        .write_all(b"GET /callback?state=state123 HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .map_err(|e| anyhow!(e))?;
    drop(stream);

    let mut valid_stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    valid_stream
        .write_all(
            b"GET /callback?code=valid_code&state=state123 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await
        .map_err(|e| anyhow!(e))?;

    let result = handle.await.map_err(|e| anyhow!(e))?;
    assert!(result.is_ok());
    assert_eq!(result?, "valid_code");
    Ok(())
}

#[tokio::test]
async fn wait_for_callback_async_surfaces_provider_error() -> Result<()> {
    let listener = bind_callback_listener(0)?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let handle = tokio::spawn(async move {
        wait_for_callback_async_on_listener(listener, "expected_state").await
    });

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .map_err(|e| anyhow!(e))?;
    use tokio::io::AsyncWriteExt;
    stream
            .write_all(
                b"GET /callback?error=access_denied&state=expected_state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .await
            .map_err(|e| anyhow!(e))?;

    let result = handle.await.map_err(|e| anyhow!(e))?;
    assert!(result.is_err());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("OAuth provider returned error")
    );
    Ok(())
}
