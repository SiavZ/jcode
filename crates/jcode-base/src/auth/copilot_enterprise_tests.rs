use super::*;

struct TestHome {
    _dir: tempfile::TempDir,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}
impl TestHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let keys = [
            "JCODE_RUNTIME_PROVIDER",
            "JCODE_ACTIVE_PROVIDER",
            "JCODE_INITIAL_PROVIDER_EXPLICIT",
            "JCODE_HOME",
            "JCODE_GLOBAL_HOME",
            "COPILOT_GITHUB_TOKEN",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "JCODE_COPILOT_ALLOW_GH_AUTH_TOKEN",
            "JCODE_COPILOT_PREMIUM",
        ];
        let previous = keys
            .into_iter()
            .map(|key| (key, std::env::var_os(key)))
            .collect();
        for key in keys {
            crate::env::remove_var(key);
        }
        crate::env::set_var("JCODE_HOME", dir.path());
        crate::env::set_var("JCODE_GLOBAL_HOME", dir.path().join("global"));
        crate::config::Config::invalidate_cache();
        invalidate_github_token_cache();
        Self {
            _dir: dir,
            previous,
        }
    }
}
impl Drop for TestHome {
    fn drop(&mut self) {
        for (key, value) in self.previous.drain(..) {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
        crate::config::Config::invalidate_cache();
        invalidate_github_token_cache();
    }
}

#[test]
fn login_is_staged_then_preserves_other_hosts_and_unknown_fields() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    save_github_token("gho_public_fixture", "public").unwrap();
    let hosts = saved_hosts_path();
    let mut before: Value = crate::storage::read_json(&hosts).unwrap();
    before["github.com"]["extra"] = serde_json::json!({"preserve":true});
    crate::storage::write_json_secret(&hosts, &before).unwrap();
    let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
    assert_eq!(CopilotEndpoints::load().unwrap().host, "github.com");
    login.finish("gho_enterprise_fixture", "tenant").unwrap();
    assert_eq!(CopilotEndpoints::load().unwrap().host, "tenant.ghe.com");
    let after: Value = crate::storage::read_json(&hosts).unwrap();
    assert_eq!(after["github.com"], before["github.com"]);
    let mut again: Value = crate::storage::read_json(&hosts).unwrap();
    again["tenant.ghe.com"]["extra"] = serde_json::json!({"preserve":true});
    crate::storage::write_json_secret(&hosts, &again).unwrap();
    CopilotLogin::begin(None)
        .unwrap()
        .finish("gho_enterprise_fixture", "tenant")
        .unwrap();
    let preserved: Value = crate::storage::read_json(&hosts).unwrap();
    assert_eq!(
        preserved["tenant.ghe.com"]["extra"],
        again["tenant.ghe.com"]["extra"]
    );
    assert_eq!(load_github_token().unwrap(), "gho_enterprise_fixture");
    let public = CopilotEndpoints::from_enterprise_url(None).unwrap();
    assert_eq!(
        load_github_token_with_endpoints(&public).unwrap(),
        "gho_public_fixture"
    );
    assert_eq!(load_github_token().unwrap(), "gho_enterprise_fixture");
}

#[test]
fn staged_login_cannot_write_into_a_replacement_home() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
    let other = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", other.path());
    assert!(login.finish("gho_stale_fixture", "old").is_err());
    assert!(!saved_hosts_path().exists());
    assert!(!crate::config::Config::path().unwrap().exists());
}

#[test]
fn stale_login_cannot_replace_new_selection_or_credentials() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    for change_credentials in [false, true] {
        let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
        if change_credentials {
            save_github_token("gho_newer_fixture", "newer").unwrap();
        } else {
            crate::config::Config::set_copilot_premium(Some("0")).unwrap();
        }
        let config_before = std::fs::read(crate::config::Config::path().unwrap()).unwrap();
        let hosts_before = std::fs::read(saved_hosts_path()).ok();
        assert!(login.finish("gho_stale_fixture", "old").is_err());
        assert_eq!(
            std::fs::read(crate::config::Config::path().unwrap()).unwrap(),
            config_before
        );
        assert_eq!(std::fs::read(saved_hosts_path()).ok(), hosts_before);
        assert_eq!(CopilotEndpoints::load().unwrap().host, "github.com");
    }
}

#[test]
fn malformed_credentials_are_never_replaced_or_trusted() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let path = saved_hosts_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for contents in ["{broken", "[]", "null"] {
        std::fs::write(&path, contents).unwrap();
        let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
        assert!(login.finish("gho_fixture", "user").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        assert!(!crate::config::Config::path().unwrap().exists());
    }
}

#[test]
fn host_validation_records_do_not_cross_block_accounts() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let failure = crate::auth::validation::ProviderValidationRecord {
        checked_at_ms: chrono::Utc::now().timestamp_millis(),
        success: false,
        provider_smoke_ok: Some(false),
        tool_smoke_ok: None,
        summary: "Copilot token exchange failed (HTTP 403)".into(),
    };
    crate::auth::validation::save("copilot", failure.clone()).unwrap();
    assert!(validation_failure_blocks_auto_use());
    CopilotLogin::begin(Some("tenant.ghe.com"))
        .unwrap()
        .finish("gho_enterprise_fixture", "tenant")
        .unwrap();
    assert!(!validation_failure_blocks_auto_use());
    crate::auth::validation::save("copilot", failure).unwrap();
    assert!(validation_failure_blocks_auto_use());
    let records = crate::auth::validation::load_all();
    assert!(records.contains_key("copilot"));
    assert!(records.contains_key("copilot:tenant.ghe.com"));
    crate::env::set_var("GH_TOKEN", "explicit_fixture");
    assert!(!validation_failure_blocks_auto_use());
}

#[test]
fn mixed_host_config_and_apps_never_return_a_different_hosts_token() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let path = ExternalCopilotAuthSource::ConfigJson.path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let public = CopilotEndpoints::from_enterprise_url(None).unwrap();
    let enterprise = CopilotEndpoints::from_enterprise_url(Some("tenant.ghe.com")).unwrap();
    let other = CopilotEndpoints::from_enterprise_url(Some("other.ghe.com")).unwrap();
    for value in [
        serde_json::json!({"tenant.ghe.com":{"token":"gho_enterprise_fixture"}}),
        serde_json::json!({"logged_in_users":[{"github_host":"tenant.ghe.com", "token":"gho_enterprise_fixture"}]}),
        serde_json::json!({"auth":{"github_host":"tenant.ghe.com", "token":"gho_enterprise_fixture"}}),
    ] {
        crate::storage::write_json_secret(&path, &value).unwrap();
        assert_eq!(
            load_token_from_config_json_with_host(&path, &enterprise).unwrap(),
            "gho_enterprise_fixture"
        );
        assert!(load_token_from_config_json_with_host(&path, &public).is_err());
        assert!(load_token_from_config_json_with_host(&path, &other).is_err());
    }
    let value = serde_json::json!({"logged_in_users":[
        {"github_host":"https://TENANT.ghe.com/", "token":"gho_enterprise_fixture"},
        {"token":"gho_legacy_public_fixture"}
    ]});
    crate::storage::write_json_secret(&path, &value).unwrap();
    assert_eq!(
        load_token_from_config_json_with_host(&path, &public).unwrap(),
        "gho_legacy_public_fixture"
    );
    assert_eq!(
        load_token_from_config_json_with_host(&path, &enterprise).unwrap(),
        "gho_enterprise_fixture"
    );
    crate::storage::write_json_secret(
        &path,
        &serde_json::json!({
            "auth":{"token":"gho_legacy_public_fixture"},
            "logged_in_users":[{"github_host":"tenant.ghe.com","token":"gho_enterprise_fixture"}]
        }),
    )
    .unwrap();
    assert_eq!(
        load_token_from_config_json_with_host(&path, &public).unwrap(),
        "gho_legacy_public_fixture"
    );
    assert_eq!(
        load_token_from_config_json_with_host(&path, &enterprise).unwrap(),
        "gho_enterprise_fixture"
    );
    let apps = ExternalCopilotAuthSource::AppsJson.path();
    crate::storage::write_json_secret(
        &apps,
        &serde_json::json!({
            "github.com:Iv1.b507a08c87ecfe98":{"oauth_token":"gho_public_fixture"},
            "tenant.ghe.com:Iv1.b507a08c87ecfe98":{"oauth_token":"gho_enterprise_fixture"},
            "other.ghe.com:Iv1.b507a08c87ecfe98":{"oauth_token":"gho_other_fixture"}
        }),
    )
    .unwrap();
    for (endpoints, expected) in [
        (public, "gho_public_fixture"),
        (enterprise, "gho_enterprise_fixture"),
        (other, "gho_other_fixture"),
    ] {
        assert_eq!(
            load_token_from_json_with_host(&apps, &endpoints.host).unwrap(),
            expected
        );
    }
}

#[test]
fn host_tokens_require_consent_and_revocation_invalidates_a_warm_cache() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let endpoints = CopilotEndpoints::from_enterprise_url(Some("tenant.ghe.com")).unwrap();
    let path = saved_hosts_path();
    crate::storage::write_json_secret(
        &path,
        &serde_json::json!({"tenant.ghe.com":{"oauth_token":"gho_enterprise_fixture"}}),
    )
    .unwrap();
    assert!(load_github_token_with_endpoints(&endpoints).is_err());
    crate::config::Config::allow_external_auth_source_for_path(COPILOT_HOSTS_AUTH_SOURCE_ID, &path)
        .unwrap();
    assert_eq!(
        load_github_token_with_endpoints(&endpoints).unwrap(),
        "gho_enterprise_fixture"
    );
    crate::config::Config::revoke_external_auth_source_for_path(
        COPILOT_HOSTS_AUTH_SOURCE_ID,
        &path,
    )
    .unwrap();
    assert!(load_github_token_with_endpoints(&endpoints).is_err());
    crate::env::set_var("GH_TOKEN", "explicit_fixture");
    assert_eq!(
        load_github_token_with_endpoints(&endpoints).unwrap(),
        "explicit_fixture"
    );
}

#[test]
fn external_consent_edit_with_unchanged_metadata_invalidates_copilot_token_cache() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    CopilotLogin::begin(Some("tenant.ghe.com"))
        .unwrap()
        .finish("gho_fixture", "tenant")
        .unwrap();
    assert_eq!(load_github_token().unwrap(), "gho_fixture");
    let path = crate::config::Config::path().unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let after = before.replace("copilot_hosts_json", "xopilot_hosts_json");
    assert_ne!(before, after);
    assert_eq!(before.len(), after.len());
    std::fs::write(&path, after).unwrap();
    std::fs::File::open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(load_github_token().is_err());
}

#[test]
fn a_fresh_jcode_login_wins_over_older_consented_imports_for_its_host() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let path = ExternalCopilotAuthSource::ConfigJson.path();
    for host in ["github.com", "tenant.ghe.com"] {
        crate::storage::write_json_secret(
            &path,
            &serde_json::json!({"logged_in_users":[{
                "github_host":host, "token":"gho_older_import_fixture"
            }]}),
        )
        .unwrap();
        crate::config::Config::allow_external_auth_source_for_path(
            COPILOT_CONFIG_JSON_SOURCE_ID,
            &path,
        )
        .unwrap();
        CopilotLogin::begin(Some(host))
            .unwrap()
            .finish("gho_explicit_login_fixture", "new")
            .unwrap();
        invalidate_github_token_cache();
        assert_eq!(load_github_token().unwrap(), "gho_explicit_login_fixture");
    }
}

fn serve_json(body: Value) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let worker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        };
        // macOS hands accepted sockets the listener's non-blocking mode.
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut bytes = vec![];
        loop {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if bytes.len() >= end + 4 + length {
                    break;
                }
            }
        }
        let body = body.to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        String::from_utf8(bytes).unwrap()
    });
    (url, worker)
}

#[test]
fn captured_protocol_rejects_bad_tokens_and_foreign_challenges_and_bounds_timeouts() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (token,expires,valid) in [("", i64::MAX,false),("fixture",0,false),("fixture",i64::MAX,true)] {
            let (url,worker) = serve_json(serde_json::json!({"token":token,"expires_at":expires}));
            let mut endpoints = CopilotEndpoints::from_enterprise_url(Some("tenant.ghe.com")).unwrap();
            endpoints.token_url = format!("{url}/token");
            assert_eq!(exchange_github_token_with_endpoints(&client,"gho_loopback_fixture",&endpoints).await.is_ok(),valid);
            let request = worker.join().unwrap();
            assert!(request.starts_with("GET /token "));
            assert!(request.to_ascii_lowercase().contains("authorization: token gho_loopback_fixture"));
        }
        for (uri,valid) in [("https://tenant.ghe.com/login/device",true),("https://foreign.ghe.com/login/device",false)] {
            let (url,worker) = serve_json(serde_json::json!({"device_code":"fixture","user_code":"CODE","verification_uri":uri,"expires_in":u64::MAX,"interval":u64::MAX}));
            let mut endpoints = CopilotEndpoints::from_enterprise_url(Some("tenant.ghe.com")).unwrap();
            endpoints.device_code_url = format!("{url}/device");
            let response = initiate_device_flow_with_endpoints(&client,&endpoints).await;
            assert_eq!(response.is_ok(),valid);
            if let Ok(challenge) = response {
                assert_eq!(challenge.expires_in,1800);
                assert_eq!(challenge.interval,1800);
            }
            let request = worker.join().unwrap();
            assert!(request.starts_with("POST /device "));
            assert!(request.contains(GITHUB_COPILOT_CLIENT_ID));
        }
    });
}

#[test]
fn copilot_commit_waits_for_a_held_config_writer_and_never_replaces_its_choice() {
    let _guard = crate::storage::lock_test_env();
    for writer_saves in [false, true] {
        let _home = TestHome::new();
        let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
        let mut held = crate::config::Config::lock_for_update().unwrap();
        let worker = std::thread::spawn(move || login.finish("gho_config_lock_fixture", "fixture"));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            !worker.is_finished(),
            "login crossed a held config transaction"
        );
        if writer_saves {
            held.provider.copilot_premium = Some("zero".into());
            held.save().unwrap();
        }
        drop(held);
        let finished = worker.join().unwrap();
        let cfg = crate::config::Config::load_strict().unwrap();
        if writer_saves {
            assert!(finished.is_err());
            assert_eq!(cfg.provider.copilot_premium.as_deref(), Some("zero"));
            assert_eq!(cfg.provider.copilot_enterprise_url, None);
            assert!(!saved_hosts_path().exists());
        } else {
            finished.unwrap();
            assert_eq!(
                cfg.provider.copilot_enterprise_url.as_deref(),
                Some("tenant.ghe.com")
            );
        }
    }
}

#[cfg(unix)]
fn linked_config() -> std::path::PathBuf {
    crate::config::Config::default().save().unwrap();
    let path = crate::config::Config::path().unwrap();
    let target = path.parent().unwrap().join("dotfiles/config.toml");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink("dotfiles/config.toml", &path).unwrap();
    target
}

#[cfg(unix)]
#[test]
fn linked_config_login_updates_the_target_and_keeps_the_link() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let target = linked_config();
    CopilotLogin::begin(Some("tenant.ghe.com"))
        .unwrap()
        .finish("gho_link_fixture", "fixture")
        .unwrap();
    let path = crate::config::Config::path().unwrap();
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let saved: crate::config::Config =
        toml::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert_eq!(
        saved.provider.copilot_enterprise_url.as_deref(),
        Some("tenant.ghe.com")
    );
}

#[cfg(unix)]
#[test]
fn linked_config_login_rejects_retargeting_even_when_contents_match() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let target = linked_config();
    save_github_token("gho_existing_link_fixture", "old").unwrap();
    let before_hosts = std::fs::read(saved_hosts_path()).unwrap();
    let before_config = std::fs::read(&target).unwrap();
    let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
    let other = target.with_file_name("other.toml");
    std::fs::write(&other, &before_config).unwrap();
    let path = crate::config::Config::path().unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    assert!(login.finish("gho_new_link_fixture", "new").is_err());
    assert_eq!(std::fs::read(&target).unwrap(), before_config);
    assert_eq!(std::fs::read(&other).unwrap(), before_config);
    assert_eq!(std::fs::read(saved_hosts_path()).unwrap(), before_hosts);
    assert_eq!(std::fs::read_link(path).unwrap(), other);
}

#[cfg(unix)]
#[test]
fn unsafe_config_links_fail_without_replacing_the_link_or_credentials() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let path = crate::config::Config::path().unwrap();
    save_github_token("gho_existing_link_fixture", "old").unwrap();
    std::fs::remove_file(&path).unwrap();
    let before = std::fs::read(saved_hosts_path()).unwrap();
    for destination in [
        std::path::PathBuf::from("missing-target"),
        path.clone(),
        path.parent().unwrap().to_path_buf(),
    ] {
        std::os::unix::fs::symlink(&destination, &path).unwrap();
        assert!(crate::config::Config::default().save().is_err());
        assert!(crate::config::Config::create_default_config_file().is_err());
        assert!(CopilotLogin::begin(Some("tenant.ghe.com")).is_err());
        assert_eq!(std::fs::read_link(&path).unwrap(), destination);
        assert_eq!(std::fs::read(saved_hosts_path()).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }
    assert!(!path.parent().unwrap().join("missing-target").exists());
}
