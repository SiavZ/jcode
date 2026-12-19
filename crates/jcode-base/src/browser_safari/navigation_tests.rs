// Purpose: Simulate cancelled, delayed and expired navigations through a scripted browser response sequence.
// Invariants: Reject stale documents and mismatched native URLs before performing page work.
// Outbound module/file tree:
// crates/jcode-base/src/browser_safari/navigation_tests.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/browser_safari/actions.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
#[tokio::test]
async fn non_waiting_open_and_navigation_bind_the_new_document_before_page_work() {
    use std::{cell::RefCell, rc::Rc};
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let captured = calls.clone();
    let mut current_url = "https://slow.example/".to_owned();
    let stub: ScriptStub = Box::new(move |language, source| {
        captured.borrow_mut().push(source.to_owned());
        if language == Some("JavaScript") {
            return Ok("0".into());
        }
        if source.contains("make new document") {
            let begin = source.find("about:blank#jcode-safari-").unwrap();
            let bootstrap = source[begin..].split('"').next().unwrap();
            return Ok(format!("9081\n{bootstrap}"));
        }
        if source.contains("set URL of targetTab") {
            anyhow::ensure!(
                !source.contains(LOAD_WAIT),
                "non-waiting caller appended the full load loop"
            );
            if source.contains("https://second.example/") {
                current_url = "https://second.example/".into();
            }
            return Ok(current_url.clone());
        }
        if source.contains("bound:") {
            anyhow::ensure!(source.contains("count of tabs of targetWindow"));
            return Ok(format!(
                "{{\"bound\":true,\"url\":{}}}\n{current_url}",
                json!(current_url)
            ));
        }
        Ok(format!("{{\"found\":true}}\n{current_url}"))
    });
    let result = SCRIPT_STUB
        .scope(RefCell::new(stub), async {
            let opened = request_for(
                "wait-false-owner",
                "newSession",
                json!({"url":"https://slow.example/","wait":false}),
            )
            .await?;
            assert_eq!(opened["tabId"], 9081);
            assert_eq!(opened["pending"], true);
            assert!(
                !calls
                    .borrow()
                    .iter()
                    .any(|source| source.contains(LOAD_WAIT))
            );
            let waited = request_for(
                "wait-false-owner",
                "waitFor",
                json!({"tabId":9081,"selector":"#ready","timeoutMs":1000}),
            )
            .await?;
            assert_eq!(waited["found"], true);
            let moved = request_for(
                "wait-false-owner",
                "navigate",
                json!({"tabId":9081,"url":"https://second.example/","wait":false}),
            )
            .await?;
            assert_eq!(moved["pending"], true);
            let before = calls.borrow().len();
            let foreign = request_for("other-owner", "getContent", json!({"tabId":9081}))
                .await
                .unwrap_err();
            assert!(foreign.to_string().contains("another Jcode session"));
            assert_eq!(calls.borrow().len(), before);
            let waited = request_for(
                "wait-false-owner",
                "waitFor",
                json!({"tabId":9081,"selector":"#ready","timeoutMs":1000}),
            )
            .await?;
            assert_eq!(waited["found"], true);
            Ok::<_, anyhow::Error>(())
        })
        .await;
    sessions().lock().await.remove(&9081);
    result.unwrap();
}

#[tokio::test]
async fn rejected_navigation_cannot_adopt_or_close_the_replacement_document() {
    use std::{cell::RefCell, rc::Rc};
    let id = 9094;
    sessions().lock().await.insert(
        id,
        Session {
            owner: "rejected-navigation-owner".into(),
            url: "https://owned.example/".into(),
            token: "owned-token".into(),
            pending_navigation: None,
        },
    );
    let adoption_attempts = Rc::new(RefCell::new(0));
    let captured = adoption_attempts.clone();
    let mut adopted = false;
    let stub: ScriptStub = Box::new(move |language, source| {
        if language == Some("JavaScript") {
            return Ok("0".into());
        }
        if source.contains("set URL of targetTab") {
            anyhow::bail!("Safari session URL changed before navigation");
        }
        if source.contains("bound:") {
            *captured.borrow_mut() += 1;
            adopted = true;
            return Ok("{\"bound\":true,\"url\":\"https://replacement.example/\"}\nhttps://replacement.example/".into());
        }
        if !adopted {
            anyhow::bail!("Safari session URL changed; refusing stale handle");
        }
        Ok(if source.contains("close targetWindow") {
            String::new()
        } else {
            "{\"content\":\"replacement document\"}\nhttps://replacement.example/".into()
        })
    });
    let (navigation, read, close) = SCRIPT_STUB
        .scope(RefCell::new(stub), async {
            let navigation = request_for(
                "rejected-navigation-owner",
                "navigate",
                json!({
                    "tabId":id,"url":"https://requested.example/","wait":false
                }),
            )
            .await;
            let read = request_for(
                "rejected-navigation-owner",
                "getContent",
                json!({"tabId":id}),
            )
            .await;
            let close =
                request_for("rejected-navigation-owner", "closeTab", json!({"tabId":id})).await;
            (navigation, read, close)
        })
        .await;
    sessions().lock().await.remove(&id);
    assert!(
        navigation
            .unwrap_err()
            .to_string()
            .contains("before navigation")
    );
    assert!(
        read.is_err(),
        "refused navigation authorized a replacement read: {read:?}"
    );
    assert!(
        close.is_err(),
        "refused navigation authorized closing a replacement: {close:?}"
    );
    assert_eq!(*adoption_attempts.borrow(), 0);
}

#[test]
fn only_waiting_navigation_runs_the_bounded_load_loop() {
    let session = Session {
        owner: "wait-owner".into(),
        url: "https://old.example/".into(),
        token: "token".into(),
        pending_navigation: None,
    };
    let target = target_script(9091, &session);
    let waiting = navigation_script(&target, "https://next.example/", "token", true);
    assert!(waiting.contains(LOAD_WAIT));
    let nowait = navigation_script(&target, "https://next.example/", "token", false);
    assert!(!nowait.contains(LOAD_WAIT));
    let after_dispatch = nowait.split_once("set URL of targetTab").unwrap().1;
    assert!(
        !after_dispatch.contains("do JavaScript"),
        "must not mark the previous document"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn pending_document_receipt_rejects_the_old_document_and_recovers_cancelled_binding() {
    let session = Session {
        owner: "nonce-owner".into(),
        url: "https://same.example/".into(),
        token: "owned-token".into(),
        pending_navigation: None,
    };
    let js = pending_navigation_js(&session, "fresh-navigation-nonce");
    let source = format!(
        "var window={{}};var location={{href:'https://same.example/'}};var document={{URL:location.href}};window[{marker}]='owned-token';const js={js};let old=JSON.parse(eval(js));if(old.bound)throw Error('old document was adopted');window={{}};let fresh=JSON.parse(eval(js));if(!fresh.bound||window[{marker}]!=='owned-token')throw Error('new document missing ownership');let retry=JSON.parse(eval(js));if(!retry.bound)throw Error('cancelled binding could not recover');window={{}};window[{marker}]='foreign-token';let refused=false;try{{eval(js)}}catch(e){{refused=String(e).includes('collision')}}if(!refused)throw Error('foreign document marker overwritten');'ok'",
        marker = json!(MARKER),
        js = json!(js)
    );
    assert_eq!(run(Some("JavaScript"), &source, 1500).await.unwrap(), "ok");
}

#[tokio::test]
async fn expired_pending_navigation_is_rejected_before_browser_access() {
    let id = 9092;
    sessions().lock().await.insert(
        id,
        Session {
            owner: "expired-owner".into(),
            url: "https://old.example/".into(),
            token: "owned-token".into(),
            pending_navigation: Some(("nonce".into(), Instant::now() - Duration::from_secs(31))),
        },
    );
    let stub: ScriptStub = Box::new(|_, _| anyhow::bail!("unexpected browser access"));
    let error = SCRIPT_STUB
        .scope(
            std::cell::RefCell::new(stub),
            request_for("expired-owner", "getContent", json!({"tabId":id})),
        )
        .await
        .unwrap_err();
    sessions().lock().await.remove(&id);
    assert!(error.to_string().contains("expired"), "{error}");
}

#[tokio::test]
async fn pending_navigation_requires_matching_document_and_native_urls_before_page_work() {
    use std::{cell::RefCell, rc::Rc};
    let id = 9093;
    sessions().lock().await.insert(
        id,
        Session {
            owner: "url-owner".into(),
            url: "https://old.example/".into(),
            token: "owned-token".into(),
            pending_navigation: Some(("nonce".into(), Instant::now())),
        },
    );
    let actions = Rc::new(RefCell::new(0));
    let captured = actions.clone();
    let stub: ScriptStub = Box::new(move |language, source| {
        if language == Some("JavaScript") {
            return Ok("0".into());
        }
        *captured.borrow_mut() += 1;
        anyhow::ensure!(
            source.contains("bound:"),
            "unattested page action dispatched"
        );
        Ok("{\"bound\":true,\"url\":\"https://document.example/\"}\nhttps://different-native.example/".into())
    });
    let error = SCRIPT_STUB
        .scope(
            RefCell::new(stub),
            request_for("url-owner", "getContent", json!({"tabId":id})),
        )
        .await
        .unwrap_err();
    sessions().lock().await.remove(&id);
    assert!(error.to_string().contains("document changed"), "{error}");
    assert_eq!(*actions.borrow(), 1);
}
