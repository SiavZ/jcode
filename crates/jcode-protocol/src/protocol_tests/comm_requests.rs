// Purpose: Check plan proposals, stdin replies, user questions, member waits and report payloads.
// Invariants: Preserve request IDs, default wait flags and optional completion reports.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/comm_requests.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_comm_propose_plan_roundtrip() -> Result<()> {
    let req = Request::CommProposePlan {
        id: 42,
        session_id: "sess_a".to_string(),
        items: vec![PlanItem {
            content: "Refactor parser".to_string(),
            status: "pending".to_string(),
            priority: "high".to_string(),
            id: "p1".to_string(),
            subsystem: None,
            file_scope: Vec::new(),
            blocked_by: vec!["p0".to_string()],
            assigned_to: Some("sess_b".to_string()),
        }],
    };
    let json = serde_json::to_string(&req)?;
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 42);
    let Request::CommProposePlan { items, .. } = decoded else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "p1");
    Ok(())
}

#[test]
fn test_stdin_response_roundtrip() -> Result<()> {
    let req = Request::StdinResponse {
        id: 99,
        request_id: "stdin-call_abc-1".to_string(),
        input: "my_password".to_string(),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"stdin_response\""));
    assert!(json.contains("\"request_id\":\"stdin-call_abc-1\""));
    assert!(json.contains("\"input\":\"my_password\""));

    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 99);
    let Request::StdinResponse {
        request_id, input, ..
    } = decoded
    else {
        return Err(anyhow!("expected StdinResponse"));
    };
    assert_eq!(request_id, "stdin-call_abc-1");
    assert_eq!(input, "my_password");
    Ok(())
}

#[test]
fn test_stdin_response_deserialize_from_json() -> Result<()> {
    let json = r#"{"type":"stdin_response","id":5,"request_id":"req-42","input":"hello world"}"#;
    let decoded = parse_request_json(json)?;
    assert_eq!(decoded.id(), 5);
    let Request::StdinResponse {
        request_id, input, ..
    } = decoded
    else {
        return Err(anyhow!("expected StdinResponse"));
    };
    assert_eq!(request_id, "req-42");
    assert_eq!(input, "hello world");
    Ok(())
}

#[test]
fn test_stdin_request_event_roundtrip() -> Result<()> {
    let event = ServerEvent::StdinRequest {
        request_id: "stdin-xyz-1".to_string(),
        prompt: "Password: ".to_string(),
        is_password: true,
        tool_call_id: "call_abc".to_string(),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"stdin_request\""));
    assert!(json.contains("\"is_password\":true"));

    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::StdinRequest {
        request_id,
        prompt,
        is_password,
        tool_call_id,
    } = decoded
    else {
        return Err(anyhow!("expected StdinRequest"));
    };
    assert_eq!(request_id, "stdin-xyz-1");
    assert_eq!(prompt, "Password: ");
    assert!(is_password);
    assert_eq!(tool_call_id, "call_abc");
    Ok(())
}

#[test]
fn test_ask_user_roundtrip() -> Result<()> {
    use jcode_message_types::ask_user::{AskUserAnswer, AskUserOption, AskUserQuestion};
    let event = ServerEvent::AskUser {
        request_id: "ask-call_1".to_string(),
        tool_call_id: "call_1".to_string(),
        questions: vec![AskUserQuestion {
            question: "Which db?".to_string(),
            header: "Database".to_string(),
            options: vec![AskUserOption {
                label: "Postgres".to_string(),
                description: "Server".to_string(),
            }],
            multi_select: true,
        }],
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"ask_user\""));
    assert!(json.contains("\"multiSelect\":true"));
    let ServerEvent::AskUser {
        request_id,
        questions,
        ..
    } = parse_event_json(json.trim())?
    else {
        return Err(anyhow!("expected AskUser"));
    };
    assert_eq!(request_id, "ask-call_1");
    // Newer daemons may add question fields; older clients must still parse.
    let extended = json.trim().replace("\"header\"", "\"future\":1,\"header\"");
    assert!(matches!(
        parse_event_json(&extended)?,
        ServerEvent::AskUser { .. }
    ));
    assert_eq!(questions[0].options[0].label, "Postgres");
    assert!(questions[0].multi_select);

    let answers = vec![AskUserAnswer {
        question: "Which db?".to_string(),
        answers: vec!["Postgres".to_string(), "custom".to_string()],
    }];
    for answers in [Some(answers), None] {
        let req = Request::AskUserResponse {
            id: 7,
            request_id: "ask-call_1".to_string(),
            answers: answers.clone(),
        };
        let json = serde_json::to_string(&req)?;
        assert!(json.contains("\"type\":\"ask_user_response\""));
        let decoded = parse_request_json(&json)?;
        assert_eq!(decoded.id(), 7);
        let Request::AskUserResponse {
            answers: decoded, ..
        } = decoded
        else {
            return Err(anyhow!("expected AskUserResponse"));
        };
        assert_eq!(decoded, answers);
    }
    Ok(())
}

#[test]
fn test_stdin_request_event_defaults() -> Result<()> {
    // is_password defaults to false when not present
    let json = r#"{"type":"stdin_request","request_id":"r1","prompt":"","tool_call_id":"tc1"}"#;
    let decoded = parse_event_json(json)?;
    let ServerEvent::StdinRequest { is_password, .. } = decoded else {
        return Err(anyhow!("expected StdinRequest"));
    };
    assert!(!is_password, "is_password should default to false");
    Ok(())
}

#[test]
fn test_comm_await_members_roundtrip() -> Result<()> {
    let req = Request::CommAwaitMembers {
        id: 55,
        session_id: "sess_waiter".to_string(),
        target_status: vec!["completed".to_string(), "stopped".to_string()],
        session_ids: vec!["sess_a".to_string(), "sess_b".to_string()],
        mode: Some("any".to_string()),
        timeout_secs: Some(120),
        background: false,
        notify: false,
        wake: false,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_await_members\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 55);
    let Request::CommAwaitMembers {
        session_id,
        target_status,
        session_ids,
        mode,
        timeout_secs,
        background,
        notify,
        wake,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommAwaitMembers"));
    };
    assert_eq!(session_id, "sess_waiter");
    assert_eq!(target_status, vec!["completed", "stopped"]);
    assert_eq!(session_ids, vec!["sess_a", "sess_b"]);
    assert_eq!(mode.as_deref(), Some("any"));
    assert_eq!(timeout_secs, Some(120));
    assert!(!background);
    assert!(!notify);
    assert!(!wake);
    Ok(())
}

#[test]
fn test_comm_await_members_defaults() -> Result<()> {
    let json =
        r#"{"type":"comm_await_members","id":1,"session_id":"s1","target_status":["completed"]}"#;
    let decoded = parse_request_json(json)?;
    let Request::CommAwaitMembers {
        session_ids,
        mode,
        timeout_secs,
        background,
        notify,
        wake,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommAwaitMembers"));
    };
    assert!(
        session_ids.is_empty(),
        "session_ids should default to empty"
    );
    assert_eq!(mode, None, "mode should default to None");
    assert_eq!(timeout_secs, None, "timeout_secs should default to None");
    assert!(background, "background should default to true");
    assert!(notify, "notify should default to true");
    assert!(wake, "wake should default to true");
    Ok(())
}

#[test]
fn test_comm_report_roundtrip() -> Result<()> {
    let req = Request::CommReport {
        id: 57,
        session_id: "sess_worker".to_string(),
        status: Some("ready".to_string()),
        message: "Implemented report action.".to_string(),
        validation: Some("Focused tests passed.".to_string()),
        follow_up: Some("None.".to_string()),
        tldr: None,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_report\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 57);
    let Request::CommReport {
        session_id,
        status,
        message,
        validation,
        follow_up,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommReport"));
    };
    assert_eq!(session_id, "sess_worker");
    assert_eq!(status.as_deref(), Some("ready"));
    assert_eq!(message, "Implemented report action.");
    assert_eq!(validation.as_deref(), Some("Focused tests passed."));
    assert_eq!(follow_up.as_deref(), Some("None."));
    Ok(())
}

#[test]
fn test_comm_report_response_roundtrip() -> Result<()> {
    let event = ServerEvent::CommReportResponse {
        id: 57,
        status: "ready".to_string(),
        message: "Report recorded.".to_string(),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"comm_report_response\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::CommReportResponse {
        id,
        status,
        message,
    } = decoded
    else {
        return Err(anyhow!("expected CommReportResponse"));
    };
    assert_eq!(id, 57);
    assert_eq!(status, "ready");
    assert_eq!(message, "Report recorded.");
    Ok(())
}

#[test]
fn test_comm_await_members_response_roundtrip() -> Result<()> {
    let event = ServerEvent::CommAwaitMembersResponse {
        id: 55,
        completed: true,
        members: vec![
            AwaitedMemberStatus {
                session_id: "sess_a".to_string(),
                friendly_name: Some("fox".to_string()),
                status: "completed".to_string(),
                done: true,
                completion_report: None,
            },
            AwaitedMemberStatus {
                session_id: "sess_b".to_string(),
                friendly_name: Some("wolf".to_string()),
                status: "stopped".to_string(),
                done: true,
                completion_report: None,
            },
        ],
        summary: "All 2 members are done: fox, wolf".to_string(),
        background_started: false,
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"comm_await_members_response\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::CommAwaitMembersResponse {
        id,
        completed,
        members,
        summary,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommAwaitMembersResponse"));
    };
    assert_eq!(id, 55);
    assert!(completed);
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].friendly_name.as_deref(), Some("fox"));
    assert!(members[0].done);
    assert_eq!(members[1].status, "stopped");
    assert!(summary.contains("fox"));
    Ok(())
}
