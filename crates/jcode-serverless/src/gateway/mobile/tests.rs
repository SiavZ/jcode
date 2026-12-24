// Purpose: Test listing, attaching, forking and clearing mobile conversations.
// Invariants: A tenant never sees sessions or files of another tenant.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/mobile/tests.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/mobile.rs
// ├── crates/jcode-serverless/src/gateway/mobile/tests/messages.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: uuid [test]
use super::*;
use crate::{SecretString, TenantId, gateway::handoff};
use serde_json::json;
use std::{path::Path, sync::Arc};

mod messages;

const OLD: &str = "session_exec-fox_1790191044353_621ff7b98fbf962b";

struct Client {
    ctx: TenantContext,
    active: Arc<TurnCancellations>,
}

impl Client {
    fn new(root: &Path, owner: &str) -> Self {
        Self {
            ctx: TenantContext::remote(
                TenantId::remote(owner).unwrap(),
                root,
                "unused",
                SecretString::new("header-only"),
            )
            .unwrap(),
            active: Arc::default(),
        }
    }

    fn request(&self, body: Value) -> Result<Value> {
        let route = |method: &str, model: &str, available| ModelRouteInfo {
            api_method: method.into(),
            model: model.into(),
            available,
            provider: "Display label".into(),
            detail: String::new(),
            usage: None,
        };
        let routes = vec![
            route("serverless:anthropic", "claude-sonnet-4-6", true),
            route("serverless:openai", "gpt-6", true),
            route("serverless:openai", "disabled", false),
        ];
        let out = request(
            &self.ctx,
            "anthropic",
            serde_json::from_value(body)?,
            &self.active,
            routes,
        )?;
        let _: ApiEvent = serde_json::from_value(out["event"].clone())?;
        Ok(out)
    }

    fn event(&self, body: Value) -> Value {
        self.request(body).unwrap()["event"].take()
    }

    fn create(&self) -> String {
        self.event(json!({"req":"create_session"}))["session"]["session_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn save(&self, id: &str, record: Value) {
        self.ctx
            .store()
            .write_scoped(
                format!("sessions/{id}.json"),
                &serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
    }
}

fn prior(prompt: &str) -> Value {
    json!({"turns":[{"prompt":prompt, "response":"reply"}], "last_turn_id":"private-id"})
}

#[test]
fn list_bounds_work_and_recovers_first_turn_without_disclosing_its_checkpoint() {
    use std::time::{Duration, UNIX_EPOCH};
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    for n in 0..105 {
        let id = format!("session_exec-old_{n}");
        client.save(&id, prior("old"));
        client
            .ctx
            .store()
            .scoped_lock_file(format!("sessions/{id}.json"))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1000 + n))
            .unwrap();
    }
    client.save(
        "session_exec-blank",
        json!({"turns":[{"prompt":"  ","response":""}]}),
    );
    client.save(
        "session_exec-invalid",
        json!({"turns":[{"prompt":"bad","response":"x"}],"context":{"history":"invalid"}}),
    );
    let id = client.create();
    client.save(&format!("{id}.checkpoint"), json!({"prompt":"private"}));
    let list =
        |limit| client.event(json!({"req":"list_sessions", "limit":limit}))["sessions"].take();
    assert_eq!(list(0), json!([]));
    assert_eq!(list(500).as_array().unwrap().len(), 100);
    assert_eq!(list(1)[0]["session_id"], "session_exec-old_104");
    let _turn = client.active.register("a", &id, "private-token").unwrap();
    let running = list(1);
    assert_eq!(running[0]["session_id"], id);
    assert_eq!(running[0]["status"], "running");
    assert!(!running.to_string().contains("private"));
}

#[test]
fn compacted_history_uses_display_pairs_not_private_summary_and_binds_legacy_provider() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    client.save(OLD, json!({"turns":[{"prompt":"old","response":"first"},{"prompt":"new","response":"last"}],
        "context":{"history":[
            {"role":"user","content":[{"type":"text","text":"## Previous Conversation Summary\n\nprivate\n\n---\n\n"}]},
            {"role":"user","content":[{"type":"text","text":"new"}]},
            {"role":"assistant","content":[{"type":"text","text":"last"}]}
        ]}}));
    client.event(json!({"req":"attach_session", "session_id":OLD}));
    let history = client.event(json!({"req":"get_history", "session_id":OLD}));
    assert!(!history.to_string().contains("private"));
    assert_eq!(history["messages"].as_array().unwrap().len(), 4);
    assert_eq!(history["messages"][0]["content"], "old");
    assert_eq!(history["messages"][3]["content"], "last");
    let input =
        serde_json::from_value(json!({"req":"send_message", "session_id":OLD, "content":"next"}))
            .unwrap();
    assert!(prepare_turn(&client.ctx, "openai", input).is_err());
}

#[test]
fn parallel_preferences_do_not_clobber_each_other() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    let id = client.create();
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            client.event(json!({"req":"set_reasoning_effort", "session_id":id, "effort":"high"}));
        });
        start.wait();
        client.event(json!({"req":"rename_session", "session_id":id, "title":"kept"}));
    });
    let settings = Settings::load(&client.ctx, &id, "anthropic").unwrap();
    assert_eq!(settings.title.as_deref(), Some("kept"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn create_attach_and_ping_do_not_materialize_a_workspace_or_fake_a_conversation() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    assert_eq!(client.event(json!({"req":"ping"}))["ev"], "pong");
    let hello = |version| {
        client.event(
            json!({"req":"hello", "client":"phone", "min_version":version, "max_version":version}),
        )
    };
    assert_eq!(hello(1)["ev"], "hello_ok");
    assert_eq!(hello(2)["code"], "unsupported_version");
    let id = client.create();
    let (time, nonce) = id
        .strip_prefix("session_exec-chat-v1_")
        .unwrap()
        .split_once('_')
        .unwrap();
    assert!(time.len() == 13 && time.parse::<u64>().is_ok());
    assert!(nonce.len() == 32 && uuid::Uuid::parse_str(nonce).is_ok());
    let session = client.event(json!({"req":"attach_session", "session_id":id}));
    assert_eq!(session["session"]["status"], "idle");
    assert_eq!(session["session"]["transcript_bytes"], 0);
    assert!(session["session"].get("working_dir").is_none());
    assert!(
        client
            .ctx
            .store()
            .read_optional(format!("sessions/{id}.json"))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        client.event(json!({"req":"list_sessions"}))["sessions"],
        json!([])
    );
    assert_eq!(
        client.event(json!({"req":"get_history", "session_id":id}))["messages"],
        json!([])
    );
    assert!(
        client
            .request(json!({"req":"create_session", "system_prompt":"no"}))
            .is_err()
    );
    assert!(
        client
            .request(json!({"req":"create_session", "read_only":true}))
            .is_err()
    );
    for path in [
        "",
        ".",
        "/home/jcode2",
        "/tmp",
        "/home/jcode/",
        "/home/jcode/.",
        "/home/jcode/a/../x",
        "/home/jcode//x",
        "/home/jcode/a\n",
        "/home/jcode/a\\b",
    ] {
        assert!(
            client
                .request(json!({"req":"create_session", "working_dir":path}))
                .is_err(),
            "{path:?}"
        );
    }
    assert!(
        client
            .request(json!({"req":"create_session", "working_dir":"/home/jcode"}))
            .is_ok()
    );
}

#[test]
fn tenant_and_namespace_scoping_includes_active_tokens_and_legacy_transcripts() {
    let root = tempfile::tempdir().unwrap();
    let a = Client::new(root.path(), "a");
    let mut b = Client::new(root.path(), "b");
    b.active = a.active.clone();
    let id = a.create();
    a.save(OLD, prior("A only"));
    b.save(OLD, prior("B only"));
    a.save("session_laptop", prior("wrong namespace"));
    a.save(
        "session_exec-checkpoint.checkpoint",
        prior("not a transcript"),
    );
    a.save("session_exec-blank", json!({"turns":[]}));
    a.save("session_exec-not-transcript", json!({"messages":[]}));
    let _b = b.active.register("b", OLD, "b-turn").unwrap();
    let _different = a.active.register("a", &id, "different-turn").unwrap();
    let attach = json!({"req":"attach_session", "session_id":OLD});
    assert!(
        a.request(attach.clone())
            .unwrap()
            .get("active_turn_id")
            .is_none()
    );
    assert_eq!(
        b.request(attach.clone()).unwrap()["active_turn_id"],
        "b-turn"
    );
    let _a = a.active.register("a", OLD, "a-turn").unwrap();
    let attached = a.request(attach).unwrap();
    assert_eq!(attached["active_turn_id"], "a-turn");
    assert_eq!(attached["event"]["session"]["status"], "running");
    let history = a
        .request(json!({"req":"get_history", "session_id":OLD}))
        .unwrap();
    assert_eq!(history["active_turn_id"], "a-turn");
    assert_eq!(
        history["event"]["messages"],
        json!([{"role":"user","content":"A only"}, {"role":"assistant","content":"reply"}])
    );
    let peek = a
        .request(json!({"req":"peek_session", "session_id":OLD, "limit":1}))
        .unwrap();
    assert!(peek.get("active_turn_id").is_none());
    assert_eq!(peek["event"]["messages"].as_array().unwrap().len(), 1);
    drop(_different);
    let list = a.request(json!({"req":"list_sessions"})).unwrap();
    assert!(!list.to_string().contains("turn"));
    assert_eq!(list["event"]["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(list["event"]["sessions"][0]["title"], "A only");
    for invalid in [
        "session_laptop",
        "session_exec-../../b",
        "session_exec-checkpoint.checkpoint",
        "session_exec-blank",
        "session_exec-not-transcript",
        "session_exec-unknown",
    ] {
        assert!(
            a.request(json!({"req":"attach_session","session_id":invalid}))
                .is_err()
        );
    }
    for req in [
        "attach_session",
        "fork_session",
        "get_history",
        "get_runtime_info",
        "clear",
    ] {
        assert!(b.request(json!({"req":req, "session_id":id})).is_err());
    }
}

#[test]
fn lease_registry_and_pending_dispatch_each_protect_clear_and_fork_is_independent() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    client.save(OLD, prior("first"));
    let cp = |unfinished| {
        client.save(&format!("{OLD}.checkpoint"), json!({
        "tenant_id":"a", "session_id":OLD, "provider":"openai", "unfinished":unfinished, "prompt":"not part of history"
    }))
    };
    cp(false);
    let rename = client
        .request(json!({"req":"rename_session", "session_id":OLD, "title":"  custom  "}))
        .unwrap();
    assert_eq!(rename["provider"], "openai");
    assert_eq!(rename["event"]["display_title"], "custom");
    let fork = client.event(json!({"req":"fork_session", "session_id":OLD}));
    let child = &fork["session"]["session_id"];
    let clear = || client.request(json!({"req":"clear", "session_id":OLD}));
    let active = client.active.register("a", OLD, "").unwrap();
    assert!(clear().is_err());
    drop(active);
    let lease = handoff::Lease::acquire(&client.ctx, OLD).unwrap().unwrap();
    assert!(clear().is_err());
    drop(lease);
    cp(true);
    assert!(clear().is_err());
    cp(false);
    for command in [
        json!({"req":"compact", "session_id":OLD}),
        json!({"req":"runtime_command", "command":"usage", "session_id":OLD}),
    ] {
        let error = client.event(command);
        assert_eq!(error["ev"], "error");
        assert_eq!(error["code"], "unknown_request");
    }
    let history =
        |id| client.event(json!({"req":"get_history", "session_id":id}))["messages"].take();
    assert_eq!(history(OLD)[0]["content"], "first");
    assert_eq!(clear().unwrap()["event"]["ev"], "ok");
    assert_eq!(history(OLD), json!([]));
    assert_eq!(history(child.as_str().unwrap())[0]["content"], "first");
    let attached = client
        .request(json!({"req":"attach_session", "session_id":OLD}))
        .unwrap();
    assert_eq!(attached["provider"], "openai");
    assert_eq!(attached["event"]["session"]["title"], "custom");
    assert_eq!(
        client.event(json!({"req":"list_sessions"}))["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[cfg(unix)]
#[test]
fn linked_transcripts_and_metadata_cannot_import_foreign_tenant_data() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let a = Client::new(root.path(), "a");
    let b = Client::new(root.path(), "b");
    let id = b.create();
    a.create();
    a.save("session_unrelated", prior("local"));
    b.save(OLD, prior("foreign"));
    for path in [format!("sessions/{OLD}.json"), format!("mobile/{id}.json")] {
        symlink(
            b.ctx.store().resolve(&path).unwrap(),
            a.ctx.store().resolve(&path).unwrap(),
        )
        .unwrap();
    }
    for session in [OLD, &id] {
        let err = a
            .request(json!({"req":"get_history", "session_id":session}))
            .unwrap_err();
        assert_eq!(err.to_string(), "Cloud session storage unavailable");
    }
    assert_eq!(
        a.event(json!({"req":"list_sessions"}))["sessions"],
        json!([])
    );
}
