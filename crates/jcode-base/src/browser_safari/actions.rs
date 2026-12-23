// Purpose: Route session-owned tab operations and generate JavaScript for supported page actions.
// Invariants: Check ownership before permission prompts and again under the operation lock, rejecting unsupported frame targets.
// Outbound module/file tree:
// crates/jcode-base/src/browser_safari/actions.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_safari/actions.rs
// ├── crates/jcode-app-core/src/tool/browser_safari.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/browser_safari/navigation_tests.rs
// └── crates/jcode-base/src/browser_safari/tests.rs
use super::*;

pub(super) fn owned_session(
    owned: &HashMap<i64, Session>,
    owner: &str,
    id: i64,
) -> Result<Session> {
    let session = owned
        .get(&id)
        .context("Unknown Safari session handle; create a new dedicated tab")?;
    if session.owner != owner {
        bail!(
            "Safari tab handle belongs to another Jcode session; create a dedicated tab for this session"
        );
    }
    anyhow::ensure!(
        !session
            .pending_navigation
            .as_ref()
            .is_some_and(|(_, started)| started.elapsed() >= PENDING_NAVIGATION_LIMIT),
        "Safari pending navigation expired; create new_tab to recover ownership"
    );
    Ok(session.clone())
}

pub(super) fn own_tabs(owned: &HashMap<i64, Session>, owner: &str, windows: &[i64]) -> Vec<Value> {
    windows
        .iter()
        .filter_map(|id| {
            owned
                .get(id)
                .filter(|s| s.owner == owner)
                .map(|s| json!({"tabId":id,"windowId":id,"url":s.url}))
        })
        .collect()
}

/// Session-scoped entry point for shared daemons. Ownership is checked before
/// permission probing, and again under the serialized operation lock.
pub async fn request_for(owner: &str, action: &str, params: Value) -> Result<Value> {
    anyhow::ensure!(
        !owner.trim().is_empty(),
        "Safari page operations require a Jcode session identity"
    );
    validate(action, &params)?;
    let creating = action == "newSession" || (action == "navigate" && params["newTab"] == true);
    if !creating && action != "listTabs" {
        let id = params["tabId"]
            .as_i64()
            .context("Safari requires tab_id from new_tab; existing user tabs cannot be adopted")?;
        let owned = sessions().lock().await;
        owned_session(&owned, owner, id)?;
    }
    if automation_permission(false).await? != 0 {
        bail!(
            "Safari Automation permission is not granted. {}",
            SETUP_HELP
        );
    }
    let timeout = params
        .get("timeoutMs")
        .or_else(|| params.get("timeout"))
        .and_then(Value::as_u64)
        .unwrap_or(5000)
        .clamp(100, 30_000);
    if creating {
        return create(owner, &params, timeout).await;
    }
    let mut owned = sessions().lock().await;
    if action == "listTabs" {
        let source = safari(
            "set rows to {}\nrepeat with w in windows\nset end of rows to (id of w) as text\nend repeat\nset AppleScript's text item delimiters to \",\"\nreturn \"[\" & (rows as text) & \"]\"",
        );
        let windows: Vec<i64> = serde_json::from_str(&run(None, &source, timeout).await?)?;
        owned.retain(|id, _| windows.contains(id));
        return Ok(
            json!({"tabs":own_tabs(&owned, owner, &windows),"windows":own_tabs(&owned, owner, &windows).into_iter().map(|tab| json!({"windowId":tab["windowId"],"tabs":[tab]})).collect::<Vec<_>>(),"user_windows":windows,"note":"Only dedicated sessions owned by this Jcode session are targetable; other windows are read-only metadata"}),
        );
    }
    let id = params["tabId"]
        .as_i64()
        .context("Safari requires tab_id from new_tab; existing user tabs cannot be adopted")?;
    let mut session = owned_session(&owned, owner, id)?;
    if params
        .get("windowId")
        .and_then(Value::as_i64)
        .is_some_and(|w| w != id)
    {
        bail!("Safari window_id does not match session tab_id");
    }
    if session.pending_navigation.is_some() {
        let wait = action == "waitFor"
            || (action == "navigate" && params["wait"].as_bool().unwrap_or(true));
        bind_pending_navigation(id, &mut session, timeout, wait).await?;
        owned.insert(id, session.clone());
    }
    let target = target_script(id, &session);
    if action == "closeTab" {
        run(
            None,
            &safari(&format!("{target}\nclose targetWindow\nreturn \"closed\"")),
            timeout,
        )
        .await?;
        owned.remove(&id);
        return Ok(json!({"closed":true,"tabId":id,"windowId":id}));
    }
    if matches!(action, "getActiveTab" | "setActiveTab") {
        run(
            None,
            &safari(&format!("{target}\nreturn \"validated\"")),
            timeout,
        )
        .await?;
        return Ok(json!({"tabId":id,"windowId":id,"url":session.url,"foreground_changed":false}));
    }
    if action == "navigate" {
        let url = params["url"].as_str().context("url required")?;
        valid_url(url)?;
        let wait = params["wait"].as_bool().unwrap_or(true);
        let source = navigation_script(&target, url, &session.token, wait);
        if !wait {
            let pending = (uuid::Uuid::new_v4().to_string(), Instant::now());
            run(None, &source, timeout).await?;
            // Failed or cancelled dispatch must not authorize adopting a replacement document.
            session.pending_navigation = Some(pending);
            owned.insert(id, session.clone());
            return Ok(json!({"navigated":true,"tabId":id,"windowId":id,"url":url,"pending":true}));
        }
        let actual_url = run(None, &source, timeout).await?;
        owned.insert(
            id,
            Session {
                owner: session.owner,
                url: actual_url.clone(),
                token: session.token,
                pending_navigation: None,
            },
        );
        return Ok(json!({"navigated":true,"tabId":id,"windowId":id,"url":actual_url}));
    }
    let js = action_script(action, &params)?;
    let poll = if action == "waitFor" {
        format!(
            "repeat 300 times\nif response is \"{{\\\"found\\\":true}}\" then exit repeat\ndelay 0.1\nset response to do JavaScript {} in targetTab\nend repeat\nif response is not \"{{\\\"found\\\":true}}\" then error \"Safari wait condition was not satisfied\"",
            quote(&js)
        )
    } else {
        String::new()
    };
    let navigation = if matches!(action, "click" | "type" | "evaluate") {
        // Only an explicitly requested potentially navigating action can renew
        // our marker. Ordinary reads/waits never adopt an external navigation.
        format!(
            "delay 0.1\n{LOAD_WAIT}\nif (count of tabs of targetWindow) is not 1 then error \"Safari session layout changed\"\nif URL of targetTab is not {} then do JavaScript {} in targetTab",
            quote(&session.url),
            quote(&marker_script(&session.token))
        )
    } else {
        String::new()
    };
    let identity_check = format!(
        "String(window[{MARKER:?}]==={})",
        serde_json::to_string(&session.token)?
    );
    let source = safari(&format!(
        "{target}\nset response to do JavaScript {} in targetTab\n{poll}\n{navigation}\nif (count of tabs of targetWindow) is not 1 then error \"Safari session layout changed during action; create new_tab to recover\"\nif (do JavaScript {} in targetTab) is not \"true\" then error \"Safari session document changed during action, including same-URL reload; create new_tab to recover\"\nreturn response & linefeed & (URL of targetTab)",
        quote(&js),
        quote(&identity_check)
    ));
    let value = run(None, &source, timeout).await?;
    let (response, actual_url) = value
        .rsplit_once('\n')
        .context("Safari omitted action URL receipt")?;
    let result = serde_json::from_str(response).context("Safari returned a non-JSON result")?;
    owned.insert(
        id,
        Session {
            owner: session.owner,
            url: actual_url.into(),
            token: session.token,
            pending_navigation: None,
        },
    );
    Ok(result)
}

pub(super) fn action_script(action: &str, params: &Value) -> Result<String> {
    let mut p = params.clone();
    p["action"] = json!(action);
    Ok(format!(
        "JSON.stringify((()=>{{const p={};const e=p.selector?document.querySelector(p.selector):document.activeElement;const required=()=>{{if(!e)throw Error('Target not found');return e}};const selector=(t)=>{{if(t.id)return '#'+CSS.escape(t.id);const a=[];while(t&&t.nodeType===1){{let n=1;let s=t;while((s=s.previousElementSibling))if(s.tagName===t.tagName)n++;a.unshift(t.tagName.toLowerCase()+':nth-of-type('+n+')');t=t.parentElement;}}return a.join(' > ');}};const items=()=>Array.from(document.querySelectorAll('a,button,input,select,textarea,[role=button]')).map(t=>({{selector:selector(t),tag:t.tagName,text:(t.type==='password'||/password|one-time-code/i.test(t.autocomplete||''))?'[redacted]':(t.innerText||t.value||'')}}));let result;switch(p.action){{\n{}\n}}return result;}})())",
        serde_json::to_string(&p)?,
        ACTIONS
    ))
}
const ACTIONS: &str = r#"
case 'getContent': {let content=p.format==='html'?document.documentElement.outerHTML:p.format==='title'?document.title:(document.body?.innerText||'');if(p.format==='annotated')content+='\n\n'+items().map(t=>'['+t.selector+'] '+t.tag+' '+t.text).join('\n');result={content,url:location.href,title:document.title};break;}
case 'getInteractables': result={elements:items()};break;
case 'evaluate': result={result:(new Function(p.script))()};break;
case 'click': {let t=p.selector?e:null;if(p.text&&!p.selector)t=Array.from(document.querySelectorAll('a,button,[role=button]')).find(x=>x.innerText===p.text);if(!t&&p.x!=null&&p.y!=null)t=document.elementFromPoint(p.x,p.y);if(!t)throw Error('Click target not found');t.click();result={clicked:true};break;}
case 'type': {const t=required();t.focus();const setter=Object.getOwnPropertyDescriptor(t instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,'value')?.set;if(!setter)throw Error('Type requires an input or textarea');setter.call(t,(p.clear?'':t.value)+p.text);t.dispatchEvent(new Event('input',{bubbles:true}));t.dispatchEvent(new Event('change',{bubbles:true}));if(p.submit)t.form?.requestSubmit();result={typed:true};break;}
case 'fillForm': for(const f of p.fields){const t=document.querySelector(f.selector);if(!t)throw Error('Field not found: '+f.selector);if(f.checked!=null){if(!(t instanceof HTMLInputElement)||!['checkbox','radio'].includes(t.type))throw Error('checked requires checkbox or radio');t.checked=f.checked;}else {const proto=t instanceof HTMLSelectElement?HTMLSelectElement.prototype:t instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;const setter=Object.getOwnPropertyDescriptor(proto,'value')?.set;if(!setter)throw Error('Unsupported field');setter.call(t,f.value);if(t instanceof HTMLSelectElement&&t.value!==f.value)throw Error('Option value not found');}t.dispatchEvent(new Event('input',{bubbles:true}));t.dispatchEvent(new Event('change',{bubbles:true}));}result={filled:true};break;
case 'waitFor': {const found=(!p.selector||!!e)&&(!(p.contains||p.text)||(document.body?.innerText||'').includes(p.contains||p.text));result={found};break;}
case 'scroll': if(p.selector)required().scrollIntoView();else if(p.scrollTo)window.scrollTo(p.scrollTo.x||0,p.scrollTo.y||0);else if(p.position==='top')window.scrollTo(0,0);else if(p.position==='bottom')window.scrollTo(0,document.body.scrollHeight);else window.scrollBy(p.x||0,p.y||0);result={scrolled:true,x:scrollX,y:scrollY};break;
"#;
