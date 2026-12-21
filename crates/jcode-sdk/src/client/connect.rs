// Purpose: Connect local, caller-supplied and shared SSH channels and negotiate harness capabilities.
// Invariants: The reader starts before Hello. Only HelloOk yields an initialized client.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/reader.rs
// ├── crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/ssh.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// ├── crates/jcode-sdk/src/native_ssh.rs
// ├── crates/jcode-sdk/src/sdk_tests/parity.rs
// └── crates/jcode-sdk/src/shared_ssh_tests.rs
use super::*;

impl JcodeClient {
    /// Start and own a private jcode instance, then connect to it.
    ///
    /// Its state and sockets are isolated from the user's interactive jcode.
    /// The last clone of this client shuts the instance down through Drop.
    pub fn launch(options: LaunchOptions) -> Result<Self> {
        let instance = Arc::new(launch_instance(&options)?);
        let connect = ConnectOptions {
            socket_path: Some(instance.socket_path.clone()),
            supports_user_response: false,
            supports_inline_html: false,
            client_name: options.client_name.clone(),
            request_timeout: options.request_timeout,
            ensure_runtime: false,
        };
        let mut client = Self::connect(connect)?;
        client.instance_home = Some(instance.jcode_home.clone());
        client.instance = Some(instance);
        Ok(client)
    }

    /// Connect to the jcode running on this machine.
    ///
    /// Use this to automate the user's own jcode: a desktop app, an editor
    /// plugin, a status dashboard. It shares the user's live sessions.
    pub fn connect(options: ConnectOptions) -> Result<Self> {
        let path = options.socket_path.clone().unwrap_or_else(api_socket_path);
        if options.ensure_runtime {
            ensure_runtime(&LaunchOptions::default(), &|_| {})?;
        }
        Self::over(
            Box::new(UnixTransport::connect(&path)?),
            &options,
            path,
            true,
            None,
        )
    }

    /// Connect over a caller-supplied transport. The seam tests use.
    pub fn connect_with(transport: Box<dyn Transport>, options: ConnectOptions) -> Result<Self> {
        let path = options.socket_path.clone().unwrap_or_else(api_socket_path);
        Self::over(transport, &options, path, false, None)
    }

    pub(super) fn over(
        transport: Box<dyn Transport>,
        options: &ConnectOptions,
        socket_path: std::path::PathBuf,
        native_socket: bool,
        ssh: Option<(SshConnectOptions, Arc<SshProcess>)>,
    ) -> Result<Self> {
        let hello_timeout = ssh
            .as_ref()
            .map(|(options, _)| options.connect_timeout)
            .or(options.request_timeout);
        let (ssh_options, ssh_process) = match ssh {
            Some((options, process)) => (Some(options), Some(process)),
            None => (None, None),
        };
        let shutdown = transport.shutdown_handle();
        let (reader, writer) = transport.split()?;
        let inner = Arc::new(Inner {
            writer: Mutex::new(writer),
            pending: Mutex::new(HashMap::new()),
            subscribers: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            next_sub: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            disconnect_reason: Mutex::new(None),
            request_timeout: options.request_timeout,
            socket_path,
            client_name: options.client_name.clone(),
            native_socket,
            ssh_process,
            shutdown,
            client_handles: AtomicUsize::new(1),
        });
        spawn_reader(Arc::clone(&inner), reader);

        let mut client = Self {
            inner,
            ssh_options,
            instance: None,
            instance_home: None,
            server: String::new(),
            capabilities: Vec::new(),
        };
        let frame = client.request_with_timeout(
            ApiRequest::Hello {
                min_version: API_VERSION_MAJOR,
                max_version: API_VERSION_MAJOR,
                client: options.client_name.clone(),
                supports_tool_output_delta: true,
                supports_user_response: options.supports_user_response,
                supports_inline_html: options.supports_inline_html,
            },
            hello_timeout,
        )?;
        match frame.event {
            ApiEvent::HelloOk {
                server,
                capabilities,
                ..
            } => {
                client.server = server;
                client.capabilities = capabilities;
                Ok(client)
            }
            ApiEvent::Error { code, message } => Err(Error::new(ErrorKind::Harness(code), message)),
            other => Err(Error::new(
                ErrorKind::HandshakeFailed,
                format!("unexpected reply to hello: {other:?}"),
            )),
        }
    }
}

#[cfg(unix)]
impl crate::SharedSshTransport {
    /// Open an independent API connection. The deadline includes waiting for
    /// concurrent initial setup, master authentication, and the API handshake.
    pub fn connect(&self) -> Result<JcodeClient> {
        self.connect_with(|command| command)
    }

    pub(crate) fn connect_with(
        &self,
        configure: impl Fn(std::process::Command) -> std::process::Command,
    ) -> Result<JcodeClient> {
        let (transport, options) = self.open_channel(configure)?;
        JcodeClient::over_ssh(transport, options)
    }
}
