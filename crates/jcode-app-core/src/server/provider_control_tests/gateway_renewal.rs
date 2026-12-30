// Purpose: Renew the key of a gateway profile while sessions on it are open, with the real runtimes.
// Invariants: A key goes only to the address it was saved for. No request leaves this machine.
use super::*;
use crate::auth::test_sandbox::AuthTestSandbox;
use crate::provider::MultiProvider;
use crate::provider::external::{
    ANTHROPIC_RUNTIME, OpenRouterRuntimeSpec, instantiate_external_provider,
    register_external_provider, register_external_provider_fallible, register_openrouter_factory,
};
use std::io::{BufRead, Read, Write};

const MODEL: &str = "claude-opus-5-5";
const KINDS: [&str; 2] = ["anthropic-compatible", "openai-compatible"];

/// Each request as `<first part of its path> <key>`.
type Asked = Arc<StdMutex<Vec<String>>>;

/// A gateway for both wire formats. It accepts every key that ends in `good`.
fn gateway(asked: Asked) -> std::net::SocketAddr {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    std::thread::spawn(move || {
        for socket in server.incoming() {
            let mut socket = socket.unwrap();
            let mut reader = std::io::BufReader::new(socket.try_clone().unwrap());
            let (mut path, mut key, mut length) = (String::new(), String::new(), 0);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().to_string();
                } else if let Some((name, value)) = line.split_once(':') {
                    match name.to_ascii_lowercase().as_str() {
                        "authorization" => key = value.trim().replace("Bearer ", ""),
                        "content-length" => length = value.trim().parse().unwrap(),
                        _ => {}
                    }
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let profile = path.split('/').nth(1).unwrap();
            asked.lock().unwrap().push(format!("{profile} {key}"));
            let events: &[&str] = if path.ends_with("/messages") {
                &[
                    r#"{"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
                    r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                    r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}"#,
                    r#"{"type":"content_block_stop","index":0}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
                    r#"{"type":"message_stop"}"#,
                ]
            } else {
                &[
                    r#"{"id":"c","choices":[{"index":0,"delta":{"role":"assistant","content":"ok"}}]}"#,
                    r#"{"id":"c","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                    "[DONE]",
                ]
            };
            let (status, kind, body) = if key.ends_with("good") {
                let body = events.iter().map(|event| {
                    // Claude names each event by its type, the other format does not.
                    match event.strip_prefix(r#"{"type":""#) {
                        Some(rest) => {
                            let name = rest.split('"').next().unwrap();
                            format!("event: {name}\ndata: {event}\n\n")
                        }
                        None => format!("data: {event}\n\n"),
                    }
                });
                ("200 OK", "text/event-stream", body.collect::<String>())
            } else {
                let error = r#"{"type":"error","error":{"type":"authentication_error","message":"revoked"}}"#;
                ("401 Unauthorized", "application/json", error.to_string())
            };
            write!(
                socket,
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    address
}

/// A daemon with the runtimes of the binary, and a gateway for its profiles.
struct Daemon {
    sandbox: Option<AuthTestSandbox>,
    previous: Option<Arc<dyn Provider>>,
    gateway: std::net::SocketAddr,
    asked: Asked,
    sessions: HashMap<String, Arc<Mutex<Agent>>>,
}

impl Daemon {
    fn start() -> Self {
        let sandbox = AuthTestSandbox::new().unwrap();
        let previous = instantiate_external_provider(ANTHROPIC_RUNTIME);
        register_external_provider(ANTHROPIC_RUNTIME, || {
            Arc::new(jcode_provider_anthropic_runtime::AnthropicProvider::new())
        });
        register_openrouter_factory(|spec| match spec {
            OpenRouterRuntimeSpec::NamedProfile { name, config } => Ok(Arc::new(
                jcode_provider_openrouter_runtime::OpenRouterProvider::new_named_openai_compatible(
                    &name, &config,
                )?,
            )),
            _ => anyhow::bail!("only named profiles here"),
        });
        let asked = Asked::default();
        Self {
            sandbox: Some(sandbox),
            previous,
            gateway: gateway(asked.clone()),
            asked,
            sessions: HashMap::new(),
        }
    }

    /// Save profiles as (name, path at the gateway, key). An inline key is in the
    /// config itself, any other in the env file of the profile.
    fn save(&self, kind: &str, inline: bool, profiles: &[(&str, &str, &str)]) {
        let sandbox = self.sandbox.as_ref().unwrap();
        let mut text = String::new();
        for (name, path, key) in profiles {
            let gateway = self.gateway;
            let login = if inline {
                format!("api_key = \"{key}\"")
            } else {
                let file = sandbox.env_file_path(&format!("{name}.env"));
                std::fs::write(file, format!("RENEWAL_TEST_KEY={key}\n")).unwrap();
                format!("api_key_env = \"RENEWAL_TEST_KEY\"\nenv_file = \"{name}.env\"")
            };
            text += &format!(
                "[providers.{name}]\ntype = \"{kind}\"\nauth = \"bearer\"\n{login}\n\
                 base_url = \"http://{gateway}/{path}\"\ndefault_model = \"{MODEL}\"\n\
                 model_catalog = false\n[[providers.{name}.models]]\nid = \"{MODEL}\"\n[[providers.{name}.models]]\nid = \"{name}:{MODEL}\"\n"
            );
        }
        std::fs::write(sandbox.root().join("config.toml"), text).unwrap();
    }

    /// Open a session on `profile`.
    fn open(&mut self, profile: &str) -> String {
        let provider = MultiProvider::new_fast();
        provider.set_model(&format!("{profile}:{MODEL}")).unwrap();
        let agent = Agent::new(Arc::new(provider), Registry::empty());
        let id = agent.session_id().to_string();
        self.sessions
            .insert(id.clone(), Arc::new(Mutex::new(agent)));
        id
    }

    /// Select the model of `profile` in an open session.
    async fn select(&self, session: &str, profile: &str) {
        let mut agent = self.sessions[session].lock().await;
        agent.set_model(&format!("{profile}:{MODEL}")).unwrap();
    }

    /// The answer to one message, or the first line of the error.
    async fn ask(&self, session: &str) -> String {
        let mut agent = self.sessions[session].lock().await;
        match agent.run_once_capture("hello").await {
            Ok(text) => text.trim().to_string(),
            Err(error) => format!("{error:#}").lines().next().unwrap().to_string(),
        }
    }

    /// What `jcode login` tells the daemon after it saved a login.
    async fn notice(&self) {
        let template: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
        let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
            self.sessions.clone(),
        ));
        let (tx, _rx) = mpsc::unbounded_channel();
        handle_notify_auth_changed_process_wide(73, None, None, &template, &sessions, &tx).await;
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        crate::provider::models::clear_gateway_profile_unavailability();
        register_openrouter_factory(|_| anyhow::bail!("no OpenRouter runtime in this test binary"));
        let previous = self.previous.take();
        register_external_provider_fallible(ANTHROPIC_RUNTIME, move || previous.clone());
        self.sandbox = None;
        crate::config::Config::invalidate_cache();
    }
}

/// A session that was open during the renewal sent its old key again. That
/// rejection then held back the profile for every session, also for new ones.
#[tokio::test]
async fn open_sessions_use_the_renewed_key_of_a_gateway_profile() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        for inline in [false, true] {
            for new_first in [false, true] {
                let mut daemon = Daemon::start();
                daemon.save(kind, inline, &[("renewed", "renewed", "old")]);
                crate::config::Config::invalidate_cache();
                let open = daemon.open("renewed");
                let rejected = daemon.ask(&open).await;
                assert_eq!(daemon.asked(), ["renewed old"], "{rejected}");

                daemon.save(kind, inline, &[("renewed", "renewed", "new-good")]);
                daemon.notice().await;
                let mut answers = Vec::new();
                if new_first {
                    let new = daemon.open("renewed");
                    answers.push(daemon.ask(&new).await);
                }
                answers.push(daemon.ask(&open).await);
                let new = daemon.open("renewed");
                answers.push(daemon.ask(&new).await);
                let asked = daemon.asked();
                if answers.iter().any(|answer| answer != "ok")
                    || asked.iter().any(|request| request != "renewed new-good")
                {
                    wrong.push(format!(
                        "{kind}, inline {inline}, new first {new_first}: {answers:?} {asked:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The profile now has another address. An open session stays at the old one until
/// its model is selected again, so the key of the new one is not for it.
#[tokio::test]
async fn a_key_for_a_new_address_is_not_sent_to_the_old_one() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        for inline in [false, true] {
            let mut daemon = Daemon::start();
            daemon.save(kind, inline, &[("moved", "before", "first-good")]);
            crate::config::Config::invalidate_cache();
            let open = daemon.open("moved");
            daemon.ask(&open).await;
            daemon.save(kind, inline, &[("moved", "before", "second-good")]);
            daemon.notice().await;
            daemon.ask(&open).await;
            daemon.save(kind, inline, &[("moved", "after", "third-good")]);
            daemon.notice().await;
            daemon.ask(&open).await;
            let new = daemon.open("moved");
            daemon.ask(&new).await;
            daemon.select(&open, "moved").await;
            daemon.ask(&open).await;
            let asked = daemon.asked();
            let wanted = [
                "before first-good",
                "before second-good",
                "before second-good",
                "after third-good",
                "after third-good",
            ];
            if asked != wanted {
                wrong.push(format!("{kind}, inline {inline}: {asked:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Profile names are case-sensitive, so `team` and `Team` are two logins.
#[tokio::test]
async fn profiles_that_differ_only_in_case_do_not_hold_back_each_other() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        let mut daemon = Daemon::start();
        let profiles = [("Team", "Team", "bad"), ("team", "team", "good")];
        daemon.save(kind, true, &profiles);
        crate::config::Config::invalidate_cache();
        let mut answers = Vec::new();
        for profile in ["team", "Team", "team", "Team"] {
            let session = daemon.open(profile);
            answers.push(daemon.ask(&session).await);
        }
        let asked = daemon.asked();
        // The rejected one is still not asked again right away.
        if asked != ["team good", "Team bad", "team good"] || answers[2] != "ok" {
            wrong.push(format!("{kind}: {answers:?} {asked:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn retired_gateway_never_rereads_a_reused_file_or_reverts_to_the_first_key() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        for inline in [false, true] {
            let mut daemon = Daemon::start();
            daemon.save(kind, inline, &[("old", "old", "first-good")]);
            crate::config::Config::invalidate_cache();
            let open = daemon.open("old");
            daemon.ask(&open).await;
            daemon.save(kind, inline, &[("old", "old", "last-good")]);
            daemon.notice().await;
            daemon.ask(&open).await;

            let other = Asked::default();
            daemon.gateway = gateway(other.clone());
            daemon.save(kind, inline, &[("new", "new", "new-good")]);
            if !inline {
                let sandbox = daemon.sandbox.as_ref().unwrap();
                let config = sandbox.root().join("config.toml");
                let text = std::fs::read_to_string(&config).unwrap();
                std::fs::write(&config, text.replace("new.env", "old.env")).unwrap();
                std::fs::write(
                    sandbox.env_file_path("old.env"),
                    "RENEWAL_TEST_KEY=new-good\n",
                )
                .unwrap();
            }
            daemon.notice().await;
            daemon.ask(&open).await;
            let new = daemon.open("new");
            daemon.ask(&new).await;
            let old = daemon.asked();
            let new = other.lock().unwrap().clone();
            if old != ["old first-good", "old last-good", "old last-good"]
                || new != ["new new-good"]
            {
                wrong.push(format!("{kind}, inline {inline}: {old:?}, {new:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Matching the profile and model alone must never authorize a different
/// destination for a copy of the transcript or an inherited worker.
#[tokio::test]
async fn inherited_gateway_checks_the_bound_transport_and_base_path() {
    use crate::server::{comm_session::SwarmSpawnSelection, headless::select_worker_model};
    use crate::session::Session;
    let mut wrong = Vec::new();
    for kind in KINDS {
        let mut daemon = Daemon::start();
        daemon.save(kind, true, &[("team", "original", "first-good")]);
        crate::config::Config::invalidate_cache();
        let id = daemon.open("team");
        daemon.select(&id, "team").await;
        assert_eq!(daemon.ask(&id).await, "ok");
        assert_eq!(daemon.asked(), ["original first-good"]);
        let other = KINDS.into_iter().find(|k| *k != kind).unwrap();
        for (transport, path, allowed) in [
            (kind, "original", true),
            (kind, "moved", false),
            (other, "original", false),
        ] {
            daemon.save(transport, true, &[("team", path, "second-good")]);
            daemon.notice().await;
            let stored = Session::load(&id).unwrap();
            let digest = stored.gateway_binding.as_deref().expect("bound profile");
            assert_eq!(digest.len(), 64);
            assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
            let mut legacy = stored.clone_for_fork();
            legacy.gateway_binding = None;
            let error = crate::server::restore_fork_route(&mut legacy, &MultiProvider::new_fast())
                .unwrap_err()
                .to_string();
            assert!(error.contains("gateway transport and endpoint"));
            assert!(!error.contains("original") && !error.contains("second-good"));
            let mut child = stored.clone_for_fork();
            if allowed {
                let runtime = MultiProvider::new_fast();
                for key in ["team", "openai-compatible:team"] {
                    child.model = Some(format!("team:{MODEL}"));
                    child.provider_key = Some(key.into());
                    child.restore_gateway(&runtime).unwrap();
                    assert_eq!(runtime.model(), format!("team:{MODEL}"));
                    let mut selection = SwarmSpawnSelection::for_fork(&child, None);
                    select_worker_model(&mut selection, &runtime, &mut Default::default()).unwrap();
                    assert_eq!(runtime.model(), format!("team:{MODEL}"));
                }
                // The same text at a selector boundary requests the bare ID.
                let mut selection =
                    SwarmSpawnSelection::for_fork(&child, Some(format!("team:{MODEL}")));
                select_worker_model(&mut selection, &runtime, &mut Default::default()).unwrap();
                assert_eq!(runtime.model(), MODEL);
            }
            let result = crate::server::restore_fork_route(&mut child, &MultiProvider::new_fast());
            if result.is_ok() != allowed {
                wrong.push(format!("fork {kind} to {transport}/{path}: {result:?}"));
            }
            // During a coordinator turn only the startup stub is available.
            let stub = Session::load_startup_stub(&id).unwrap();
            assert_eq!(stub.gateway_binding, stored.gateway_binding);
            for explicit in [false, true] {
                let choice = explicit.then(|| format!("team:{MODEL}"));
                let mut selection = SwarmSpawnSelection::for_fork(&stub, choice);
                let mut accounts = crate::session_accounts::AccountInheritance::from_session(&stub);
                let result =
                    select_worker_model(&mut selection, &MultiProvider::new_fast(), &mut accounts);
                if result.is_ok() != (explicit || allowed) {
                    wrong.push(format!(
                        "worker {kind} to {transport}/{path}, explicit {explicit}: {result:?}"
                    ));
                }
            }
            assert!(daemon.asked().is_empty());
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn gateway_binding_rejects_sensitive_or_ambiguous_urls() {
    for base in [
        "http://user:example@127.0.0.1/test",
        "http://127.0.0.1/test?token=example",
        "http://127.0.0.1/test#example",
        "unavailable",
    ] {
        assert!(jcode_base::provider_catalog::gateway_binding("openai-compatible", base).is_none());
    }
}

/// A feedback fork can request a destination distinct from the parent.
/// It must pin that explicit choice by the time the child is saved.
#[tokio::test]
async fn explicit_feedback_gateway_survives_attach_but_not_a_later_move() {
    for kind in KINDS {
        let daemon = Daemon::start();
        daemon.save(kind, true, &[("reviewer", "requested", "first-good")]);
        crate::config::Config::invalidate_cache();
        let mut child = crate::session::Session::create(None, None);
        child.model = Some("parent-model".into());
        crate::server::apply_feedback_model_override(&mut child, format!("reviewer:{MODEL}"));
        let mut attached = child.clone();
        crate::server::restore_fork_route(&mut attached, &MultiProvider::new_fast()).unwrap();
        daemon.save(kind, true, &[("reviewer", "elsewhere", "second-good")]);
        daemon.notice().await;
        assert!(crate::server::restore_fork_route(&mut child, &MultiProvider::new_fast()).is_err());
        assert!(daemon.asked().is_empty());
    }
}

#[tokio::test]
async fn cold_gateway_restore_checks_the_parent_and_legacy_child_before_install() {
    use crate::session::Session;
    let mut accepted = Vec::new();
    for kind in KINDS {
        let mut daemon = Daemon::start();
        daemon.save(kind, true, &[("team", "original", "first-good")]);
        crate::config::Config::invalidate_cache();
        let id = daemon.open("team");
        daemon.select(&id, "team").await;
        assert_eq!(daemon.ask(&id).await, "ok");
        daemon.sessions.clear();
        let saved = Session::load(&id).unwrap();
        let mut legacy = saved.clone_for_fork();
        legacy.retained_through = None;
        legacy.gateway_binding = None;
        legacy.save_prepared().unwrap();
        daemon.save(kind, true, &[("team", "moved", "second-good")]);
        crate::config::Config::invalidate_cache();
        for target in [&saved, &legacy] {
            let mut agent = Agent::new(Arc::new(MultiProvider::new_fast()), Registry::empty());
            let prior = agent.session_id().to_owned();
            if agent.restore_session(&target.id).is_ok() {
                accepted.push((kind, target.parent_id.is_some()));
            } else {
                assert_eq!(agent.session_id(), prior);
                assert_eq!(
                    Session::load(&target.id).unwrap().gateway_binding,
                    target.gateway_binding
                );
            }
        }
        let choose = |token| Session::reselect_gateway(&legacy.id, "team:claude-opus-5-5", token);
        let preview = choose(None).unwrap();
        let token = preview.split_whitespace().last().unwrap();
        let held = Session::lock_execution(&legacy.id).unwrap();
        assert!(choose(Some(token)).is_err());
        drop(held);
        choose(Some(token)).unwrap();
        assert!(choose(Some(token)).is_err());
        assert_eq!(daemon.asked(), ["original first-good"]);
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}
