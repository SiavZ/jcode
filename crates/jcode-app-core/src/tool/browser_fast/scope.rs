// Purpose: Bind offered actions to the parent browser, tab, window and frame and recheck target identity.
// Invariants: Reject raw scope escapes and duplicate click dispatch. Exact actions require an unchanged observation.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_fast/scope.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser_fast/scope.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_actions.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/candidates.rs
// └── crates/jcode-app-core/src/tool/browser_fast_tests/progress.rs
use super::super::{BrowserInput, request::bridge_request};
use anyhow::{Context, Result};
use serde_json::{Value, json};

pub(super) const MAX_OPTIONS: usize = 240; // Includes four terminal/help options, below Jev's 255 limit.

pub(super) fn scoped(mut input: BrowserInput, parent: &BrowserInput) -> Result<BrowserInput> {
    for (name, actual, expected) in [
        ("tab", input.tab_id, parent.tab_id),
        ("window", input.window_id, parent.window_id),
        ("frame", input.frame_id, Some(parent.frame_id.unwrap_or(0))),
    ] {
        anyhow::ensure!(
            actual.is_none() || actual == expected,
            "Candidate escapes {name} scope"
        );
    }
    anyhow::ensure!(
        input.browser.is_none() || input.browser == parent.browser,
        "Candidate changes browser"
    );
    anyhow::ensure!(
        input.all_frames != Some(true) && input.new_tab != Some(true),
        "Candidate escapes tab/frame scope"
    );
    anyhow::ensure!(
        !matches!(
            input.action.as_str(),
            "handoff" | "setup" | "new_tab" | "list_tabs" | "get_active_tab" | "status"
        ),
        "Action cannot run inside a scoped handoff"
    );
    if parent.frame_id.unwrap_or(0) != 0 {
        anyhow::ensure!(
            !matches!(
                input.action.as_str(),
                "open" | "screenshot" | "list_frames" | "select_tab"
            ) && !matches!(
                input.provider_action.as_deref(),
                Some("navigate" | "screenshot" | "listFrames" | "setActiveTab")
            ),
            "Whole-tab action cannot honor a nonzero frame scope"
        );
    }
    input.handoff_single_click = true;
    input.tab_id = parent.tab_id;
    input.window_id = parent.window_id;
    input.frame_id = Some(parent.frame_id.unwrap_or(0));
    input.all_frames = Some(false);
    input.browser = parent.browser.clone();
    // Raw provider params replace common targeting in bridge_request. Restrict commands and
    // keys, reject alternate/nested scope knobs, then inject our authoritative scope.
    if input.action == "provider_command" {
        let command = input.provider_action.as_deref().unwrap_or("");
        let allowed: &[&str] = match command {
            "navigate" => &["url", "wait", "timeoutMs"],
            "getContent" => &["format"],
            "getInteractables" | "listFrames" => &[],
            "click" => &["selector", "text", "x", "y", "dispatchEvents"],
            "type" => &["selector", "text", "clear", "submit"],
            "fillForm" => &["fields"],
            "waitFor" => &["selector", "contains", "timeout"],
            "screenshot" => &["selector", "path", "format"],
            "evaluate" => &["script", "pageWorld"],
            "scroll" => &["selector", "x", "y", "position", "behavior", "scrollTo"],
            "uploadFile" => &["selector", "filePath", "fileName"],
            "setActiveTab" => &["focus"],
            _ => anyhow::bail!("Raw provider command cannot be safely scoped"),
        };
        let mut raw = input
            .params
            .take()
            .unwrap_or(json!({}))
            .as_object()
            .cloned()
            .context("Raw params must be an object")?;
        for (key, value) in &raw {
            let expected = match key.as_str() {
                "tabId" => input.tab_id,
                "windowId" => input.window_id,
                "frameId" => input.frame_id,
                _ => None,
            };
            if matches!(key.as_str(), "tabId" | "windowId" | "frameId") {
                anyhow::ensure!(
                    expected.is_some() && value.as_i64() == expected,
                    "Raw params escape scope"
                );
            } else if key == "allFrames" {
                anyhow::ensure!(value == &json!(false), "Raw params escape frame scope");
            } else {
                anyhow::ensure!(
                    allowed.contains(&key.as_str()),
                    "Unsupported raw parameter {key}"
                );
                // Only known structured payloads are allowed; their member keys are validated.
                if key == "fields" {
                    let fields = value.as_array().context("fields must be an array")?;
                    for field in fields {
                        let obj = field.as_object().context("field must be an object")?;
                        anyhow::ensure!(
                            obj.keys()
                                .all(|k| matches!(k.as_str(), "selector" | "value" | "checked")),
                            "Unsupported field parameter"
                        );
                        anyhow::ensure!(
                            obj.values().all(|v| v.is_string() || v.is_boolean()),
                            "Invalid field parameter"
                        );
                    }
                } else if key == "scrollTo" {
                    let obj = value.as_object().context("scrollTo must be an object")?;
                    anyhow::ensure!(
                        obj.iter()
                            .all(|(k, v)| matches!(k.as_str(), "x" | "y") && v.is_number()),
                        "Invalid scroll target"
                    );
                } else {
                    anyhow::ensure!(
                        !value.is_object() && !value.is_array(),
                        "Nested raw parameters are not allowed"
                    );
                }
            }
        }
        if command == "click" {
            anyhow::ensure!(
                raw.get("dispatchEvents").is_none_or(|v| v == &json!(false)),
                "Handoff click must disable duplicate synthetic dispatch"
            );
            raw.insert("dispatchEvents".into(), json!(false));
        }
        raw.insert("tabId".into(), json!(input.tab_id));
        if let Some(window) = input.window_id {
            raw.insert("windowId".into(), json!(window));
        }
        raw.insert("frameId".into(), json!(input.frame_id));
        raw.insert("allFrames".into(), json!(false));
        input.params = Some(Value::Object(raw));
    } else {
        anyhow::ensure!(
            input.params.is_none() && input.provider_action.is_none(),
            "Raw parameters require provider_command"
        );
    }
    // Validate high-level action and its required fields before exposing an option.
    bridge_request(&input.action, &input)?;
    Ok(input)
}

pub(super) struct Candidate {
    pub(super) label: String,
    pub(super) input: BrowserInput,
    pub(super) exact_index: Option<usize>,
}

// Irrelevant timers/ads may change while Jev decides. Auto-generated actions need
// the same page and identical target, not an identical whole-document snapshot.
// Exact scripts have opaque effects, so retain the conservative full-page check.
pub(super) fn action_still_valid(chosen: &Candidate, before: &Value, fresh: &Value) -> bool {
    if fresh["sensitive"] == true
        || before["url"] != fresh["url"]
        || before["document_id"] != fresh["document_id"]
    {
        return false;
    }
    if chosen.exact_index.is_some() {
        return before == fresh;
    }
    if chosen.input.action == "wait" {
        return true;
    }
    if let Some(selector) = chosen.input.selector.as_deref() {
        for key in ["elements", "scroll_containers"] {
            let find = |page: &Value| {
                page[key]
                    .as_array()
                    .and_then(|items| items.iter().find(|e| e["selector"] == selector))
                    .cloned()
            };
            if let Some(target) = find(before) {
                return find(fresh).as_ref() == Some(&target);
            }
        }
        return false;
    }
    matches!(chosen.input.action.as_str(), "scroll" | "wait")
}
