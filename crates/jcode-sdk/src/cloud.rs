// Purpose: Drive account sign-in, host wake and provisioning, device push requests and optional SSH connection.
// Invariants: Authenticated operations use the account endpoint. Provisioning observes cancellation and a deadline.
// Outbound module/file tree:
// crates/jcode-sdk/src/cloud.rs
// ├── crates/jcode-sdk/src/cloud/tests.rs
// ├── crates/jcode-sdk/src/cloud/timing.rs
// ├── crates/jcode-sdk/src/cloud/timing_tests.rs
// ├── crates/jcode-sdk/src/cloud/transport.rs
// ├── crates/jcode-sdk/src/cloud/transport_tests.rs
// ├── crates/jcode-sdk/src/cloud/types.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/native_ssh.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/cloud.rs
// ├── crates/jcode-sdk/src/cloud/tests.rs
// ├── crates/jcode-sdk/src/cloud/timing_tests.rs
// ├── crates/jcode-sdk/src/cloud/transport.rs
// ├── crates/jcode-sdk/src/cloud/transport_tests.rs
// └── crates/jcode-sdk/src/lib.rs
//! Jcode Cloud: account sign-in and the managed host's connection target.
//!
//! Shared by every client of the Jcode Cloud control plane (desktop, iOS, CLI
//! tools) so sign-in, wake/provision polling and host-key pinning behave the
//! same everywhere. Blocking HTTP via `ureq`, no async runtime, no `ssh`
//! binary: it builds unchanged for iOS.
//!
//! ```no_run
//! use jcode_sdk::cloud::CloudClient;
//! let cloud = CloudClient::new("my-app");
//! let token = cloud.start_email_login("me@example.com")?;
//! let account = cloud.verify_email_login(&token, "123456")?;
//! # let key_public_openssh = String::new();
//! let target = cloud.wait_for_host(&account, &key_public_openssh, &|m| println!("{m}"), &|| false)?;
//! println!("{}@{}:{}", target.user, target.address, target.port);
//! # Ok::<(), jcode_sdk::Error>(())
//! ```
//!
//! With the `ssh-native` feature, [`connect`] does the whole thing (fresh key,
//! wake, pinned in-process SSH, handshake) and returns a [`crate::JcodeClient`].

use crate::{Error, ErrorKind, Result};
use serde::Deserialize;
use std::time::{Duration, Instant};

mod timing;
#[cfg(test)]
mod timing_tests;
#[cfg(test)]
mod transport_tests;

/// How long [`CloudClient::wait_for_host`] waits for a host to provision.
pub const PROVISION_DEADLINE: Duration = Duration::from_secs(8 * 60);
const POLL_INTERVAL: Duration = Duration::from_secs(4);

mod transport;
mod types;
pub use types::{
    Account, CloudTarget, ConnectReply, DEFAULT_API_BASE, DeviceLogin, PushDevice, PushEnvironment,
    PushKind, PushNotification, PushReceipt, push_token_hex,
};

/// Talks to the Jcode Cloud control plane.
#[derive(Debug, Clone)]
pub struct CloudClient {
    /// e.g. `https://api.jcode.sh/v1`, no trailing slash.
    pub api_base: String,
    /// Identifies the app to the account service (`jcode-ios`, `jcode-desktop`).
    pub client_name: String,
    pub timeout: Duration,
    /// Delay between host wake/provision polls.
    pub poll_interval: Duration,
}

impl CloudClient {
    pub fn new(client_name: impl Into<String>) -> Self {
        Self {
            api_base: DEFAULT_API_BASE.into(),
            client_name: client_name.into(),
            timeout: Duration::from_secs(30),
            poll_interval: POLL_INTERVAL,
        }
    }

    pub fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_string();
        self
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.api_base)
    }

    fn account(&self, reply: LoginReply) -> Account {
        Account {
            api_key: reply.api_key,
            email: reply.email,
            given_name: reply.given_name,
            name: reply.name,
            api_base: self.api_base.clone(),
        }
    }

    /// Refresh profile names using the account's API endpoint and credentials.
    /// Missing or null names from older servers preserve the cached values.
    pub fn refresh_account_profile(&self, account: &Account) -> Result<Account> {
        #[derive(Deserialize)]
        struct Profile {
            #[serde(default)]
            given_name: Option<String>,
            #[serde(default)]
            name: Option<String>,
        }
        let client = Self {
            api_base: account.api_base.trim_end_matches('/').to_string(),
            ..self.clone()
        };
        let (status, body) = client.send_raw(
            "GET",
            "/auth/verify",
            Some(&account.api_key),
            serde_json::Value::Null,
        )?;
        if !(200..300).contains(&status) {
            let err = &body["error"];
            return Err(describe(
                status,
                err["code"].as_str().unwrap_or(""),
                err["message"].as_str().unwrap_or(""),
            ));
        }
        let profile: Profile = serde_json::from_value(body).map_err(|e| {
            Error::new(
                ErrorKind::UnexpectedReply,
                format!("Unexpected reply from jcode.sh: {e}"),
            )
        })?;
        Ok(Account {
            given_name: profile.given_name.or_else(|| account.given_name.clone()),
            name: profile.name.or_else(|| account.name.clone()),
            ..account.clone()
        })
    }

    /// Email a 6-digit code. Returns the login token for [`Self::verify_email_login`].
    pub fn start_email_login(&self, email: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Start {
            login_token: String,
        }
        let r: Start = self.post(
            "/auth/email/start",
            None,
            serde_json::json!({"email": email, "client_name": self.client_name}),
        )?;
        Ok(r.login_token)
    }

    pub fn verify_email_login(&self, login_token: &str, code: &str) -> Result<Account> {
        let r: LoginReply = self.post(
            "/auth/email/verify",
            None,
            serde_json::json!({"login_token": login_token, "code": code}),
        )?;
        Ok(self.account(r))
    }

    /// Start a browser sign-in (device flow).
    pub fn start_device_login(&self) -> Result<DeviceLogin> {
        self.post(
            "/auth/device",
            None,
            serde_json::json!({"client_name": self.client_name}),
        )
    }

    /// Poll once. `Ok(None)` while the user has not approved yet.
    /// `slow_down` raises `login.interval`.
    pub fn poll_device_login(&self, login: &mut DeviceLogin) -> Result<Option<Account>> {
        let (status, body) = self.post_raw(
            "/auth/token",
            None,
            serde_json::json!({"device_code": login.device_code}),
        )?;
        if (200..300).contains(&status) {
            let r: LoginReply = timing::measured("reply_decode", "device_poll", || {
                serde_json::from_value(body).map_err(|e| {
                    Error::new(
                        ErrorKind::UnexpectedReply,
                        format!("Unexpected reply from jcode.sh: {e}"),
                    )
                })
            })?;
            return Ok(Some(self.account(r)));
        }
        let err = &body["error"];
        match err["code"].as_str().unwrap_or("") {
            "authorization_pending" => Ok(None),
            "slow_down" => {
                login.interval = err["interval"]
                    .as_u64()
                    .or(body["interval"].as_u64())
                    .unwrap_or(login.interval + 2);
                Ok(None)
            }
            code => Err(describe(
                status,
                code,
                err["message"].as_str().unwrap_or(""),
            )),
        }
    }

    /// Poll until approved, expired, or `cancelled()` returns true.
    pub fn wait_for_device_login(
        &self,
        login: &DeviceLogin,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Account> {
        let mut login = login.clone();
        let deadline = Instant::now()
            + Duration::from_secs(if login.expires_in > 0 {
                login.expires_in
            } else {
                900
            });
        loop {
            sleep_unless(Duration::from_secs(login.interval.max(2)), cancelled)?;
            if Instant::now() > deadline {
                return Err(Error::new(
                    ErrorKind::CloudAuth,
                    "Sign-in expired. Try again.",
                ));
            }
            if let Some(account) = self.poll_device_login(&mut login)? {
                return Ok(account);
            }
        }
    }

    /// Ask the control plane to authorize `public_key_openssh` on the
    /// account's host for a short window, waking or provisioning it.
    pub fn request_host_connect(
        &self,
        account: &Account,
        public_key_openssh: &str,
    ) -> Result<ConnectReply> {
        let client = Self {
            api_base: account.api_base.trim_end_matches('/').to_string(),
            ..self.clone()
        };
        client.post(
            "/cloud/host/connect",
            Some(&account.api_key),
            serde_json::json!({"public_key": public_key_openssh}),
        )
    }

    /// Poll [`Self::request_host_connect`] until the host is ready, reporting
    /// human-readable progress, for at most [`PROVISION_DEADLINE`].
    pub fn wait_for_host(
        &self,
        account: &Account,
        public_key_openssh: &str,
        progress: &dyn Fn(&str),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CloudTarget> {
        self.wait_for_host_until(
            account,
            public_key_openssh,
            progress,
            cancelled,
            Instant::now() + PROVISION_DEADLINE,
        )
    }

    fn wait_for_host_until(
        &self,
        account: &Account,
        public_key_openssh: &str,
        progress: &dyn Fn(&str),
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<CloudTarget> {
        timing::measured("total", "wait_for_host", || {
            let mut last = String::new();
            loop {
                let reply = timing::measured("poll", "wait_for_host", || {
                    self.request_host_connect(account, public_key_openssh)
                })?;
                if reply.ready {
                    return CloudTarget::from_reply(&reply);
                }
                let message = reply
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("Jcode Cloud machine is {}…", reply.state));
                if message != last {
                    progress(&message);
                    last = message;
                }
                if Instant::now() >= deadline {
                    return Err(Error::new(
                        ErrorKind::StartupTimeout,
                        "Jcode Cloud did not become ready in time. Retry to keep waiting.",
                    ));
                }
                timing::measured("poll_wait", "wait_for_host", || {
                    sleep_unless(self.poll_interval, cancelled)
                })?;
            }
        })
    }

    /// Register this device's APNs token so the account's jcode servers can
    /// push to it. `token_hex` is the lowercase hex APNs device token.
    pub fn register_push_device(&self, account: &Account, device: &PushDevice) -> Result<()> {
        let body = serde_json::to_value(device)
            .map_err(|e| Error::new(ErrorKind::Transport, e.to_string()))?;
        self.account_call(account, "POST", "/push/devices", body)
    }

    /// Forget an APNs token (sign-out, notifications turned off).
    pub fn unregister_push_device(&self, account: &Account, token_hex: &str) -> Result<()> {
        self.account_call(
            account,
            "DELETE",
            "/push/devices",
            serde_json::json!({"token": token_hex}),
        )
    }

    /// Reset the account's unread badge (the app came to the foreground).
    pub fn reset_push_badge(&self, account: &Account) -> Result<()> {
        self.account_call(
            account,
            "POST",
            "/push/badge",
            serde_json::json!({"count": 0}),
        )
    }

    /// Ask the control plane to push `notification` to every device on the
    /// account. Servers call this with their own account key.
    pub fn send_push(
        &self,
        account: &Account,
        notification: &PushNotification,
    ) -> Result<PushReceipt> {
        let client = Self {
            api_base: account.api_base.trim_end_matches('/').to_string(),
            ..self.clone()
        };
        let body = serde_json::to_value(notification)
            .map_err(|e| Error::new(ErrorKind::Transport, e.to_string()))?;
        client.post("/push/send", Some(&account.api_key), body)
    }

    fn account_call(
        &self,
        account: &Account,
        method: &str,
        path: &str,
        body: serde_json::Value,
    ) -> Result<()> {
        let client = Self {
            api_base: account.api_base.trim_end_matches('/').to_string(),
            ..self.clone()
        };
        let (status, body) = client.send_raw(method, path, Some(&account.api_key), body)?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        let err = &body["error"];
        Err(describe(
            status,
            err["code"].as_str().unwrap_or(""),
            err["message"].as_str().unwrap_or(""),
        ))
    }
}

#[derive(Deserialize)]
struct LoginReply {
    api_key: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    given_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

fn sleep_unless(total: Duration, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let until = Instant::now() + total;
    while Instant::now() < until {
        if cancelled() {
            return Err(Error::new(ErrorKind::Cancelled, "cancelled"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Map a control-plane error to an SDK error with a sentence a user can act on.
pub fn describe(status: u16, code: &str, message: &str) -> Error {
    match (status, code) {
        (401, _) => Error::new(
            ErrorKind::CloudAuth,
            "Your Jcode sign-in has expired. Sign in again.",
        ),
        (402, "cloud_not_entitled") => Error::new(
            ErrorKind::CloudNotEntitled,
            "Jcode Cloud requires an active paid Jcode subscription.",
        ),
        (402, _) if !message.is_empty() => Error::new(ErrorKind::CloudNotEntitled, message),
        (400..500, _) if !message.is_empty() => Error::new(ErrorKind::InvalidOption, message),
        _ if !message.is_empty() => Error::new(ErrorKind::Transport, message),
        _ => Error::new(
            ErrorKind::Transport,
            format!("Request failed (HTTP {status})"),
        ),
    }
}

/// Wake the account's host and connect a client over in-process SSH: fresh
/// ed25519 key, pinned host keys, `jcode api --stdio`. No `ssh` binary.
#[cfg(feature = "ssh-native")]
pub fn connect(
    cloud: &CloudClient,
    account: &Account,
    progress: &dyn Fn(&str),
    cancelled: &dyn Fn() -> bool,
) -> Result<crate::JcodeClient> {
    let key = crate::native_ssh::NativeSshKey::generate(&cloud.client_name)?;
    let target = cloud.wait_for_host(account, key.public_openssh(), progress, cancelled)?;
    progress("Connecting to your Jcode Cloud machine…");
    let mut options = crate::NativeSshOptions::new(target, key);
    options.client_name = cloud.client_name.clone();
    crate::JcodeClient::connect_native_ssh(options)
}

#[cfg(test)]
mod tests;
