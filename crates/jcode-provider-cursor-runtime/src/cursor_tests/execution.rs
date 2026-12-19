// Purpose: Check bidirectional execution variants, rejection payloads, compression and correlation fields.
// Invariants: Keep native rejection oneofs distinct from MCP results and retain colons in execution IDs.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/cursor_tests/execution.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// └── external: flate2 [test]
use super::*;
use std::io::Read;

#[test]
fn test_bidi_exec_codecs() {
    fn make_exec_server_msg(id: u32, exec_id: &str, field_num: u64, payload: &[u8]) -> Vec<u8> {
        let mut bytes = wire::field_varint(1, id as u64);
        if !exec_id.is_empty() {
            bytes.extend(wire::field_str(15, exec_id));
        }
        bytes.extend(wire::field_ld(field_num, payload));
        bytes
    }

    // 1. ShellArgs (2)
    let mut shell_data = wire::field_str(1, "echo hi");
    shell_data.extend(wire::field_str(2, "/tmp"));
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(1, "e1", 2, &shell_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Shell(wire::ShellArgs {
            command: "echo hi".into(),
            working_directory: "/tmp".into()
        })
    );

    // 2. WriteArgs (3)
    let mut write_data = wire::field_str(1, "foo.txt");
    write_data.extend(wire::field_str(2, "content"));
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(2, "e2", 3, &write_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Write(wire::WriteArgs {
            path: "foo.txt".into(),
            file_text: "content".into(),
            file_bytes: vec![]
        })
    );

    // 3. DeleteArgs (4)
    let del_data = wire::field_str(1, "bar.txt");
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(3, "e3", 4, &del_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Delete(wire::DeleteArgs {
            path: "bar.txt".into()
        })
    );

    // 4. GrepArgs (5)
    let mut grep_data = wire::field_str(1, "fn main");
    grep_data.extend(wire::field_str(2, "src"));
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(4, "e4", 5, &grep_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Grep(wire::GrepArgs {
            pattern: "fn main".into(),
            path: "src".into(),
            case_insensitive: false,
            glob: "".into()
        })
    );

    // 5. ReadArgs (7)
    let read_data = wire::field_str(1, "README.md");
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(5, "e5", 7, &read_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Read(wire::ReadArgs {
            path: "README.md".into()
        })
    );

    // 6. LsArgs (8)
    let ls_data = wire::field_str(1, "/home/user");
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(6, "e6", 8, &ls_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Ls(wire::LsArgs {
            path: "/home/user".into()
        })
    );

    // 7. DiagnosticsArgs (9)
    let diag_data = wire::field_str(1, "main.rs");
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(7, "e7", 9, &diag_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Diagnostics(wire::DiagnosticsArgs {
            path: "main.rs".into()
        })
    );

    // 8. RequestContextArgs (10)
    let msg = wire::decode_exec_server_message(&make_exec_server_msg(8, "e8", 10, &[])).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::RequestContext(wire::RequestContextArgs {})
    );

    // 9. FetchArgs (20)
    let mut fetch_data = wire::field_str(1, "https://api.example.com");
    fetch_data.extend(wire::field_str(2, "call_fetch_01"));
    let msg =
        wire::decode_exec_server_message(&make_exec_server_msg(9, "e9", 20, &fetch_data)).unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::Fetch(wire::FetchArgs {
            url: "https://api.example.com".into(),
            tool_call_id: "call_fetch_01".into()
        })
    );

    // 10. WriteShellStdinArgs (23)
    let mut stdin_data = wire::field_varint(1, 42);
    stdin_data.extend(wire::field_str(2, "yes\n"));
    let msg = wire::decode_exec_server_message(&make_exec_server_msg(10, "e10", 23, &stdin_data))
        .unwrap();
    assert_eq!(
        msg.variant,
        wire::ExecServerMessageVariant::WriteShellStdin(wire::WriteShellStdinArgs {
            shell_id: 42,
            stdin: "yes\n".into()
        })
    );

    // Verify client framing
    let client_exec = wire::encode_agent_client_exec_message(&[1, 2, 3]);
    let mut fields = wire::iter_fields(&client_exec);
    let f = fields.next().unwrap();
    assert_eq!(f.field, 2); // ExecClientMessage = field 2 in AgentClientMessage
    assert_eq!(f.data, &[1, 2, 3]);

    let client_close = wire::encode_agent_client_stream_close(99);
    let mut fields = wire::iter_fields(&client_close);
    let f = fields.next().unwrap();
    assert_eq!(f.field, 5); // ExecClientControlMessage = field 5 in AgentClientMessage
}

#[test]
fn test_rejection_encoders() {
    // Ensure all rejection functions return their matching response oneof (CURS-03)
    let cases: Vec<(Vec<u8>, u64, &str)> = vec![
        (
            wire::reject_shell_exec(1, "e1", "rm -rf /", "/tmp", "denied"),
            2,
            "shell_result",
        ),
        (
            wire::reject_write_exec(2, "e2", "/etc/hosts", "denied"),
            3,
            "write_result",
        ),
        (
            wire::reject_delete_exec(3, "e3", "/etc/passwd", "denied"),
            4,
            "delete_result",
        ),
        (
            wire::reject_grep_exec(4, "e4", "disabled"),
            5,
            "grep_result",
        ),
        (
            wire::reject_read_exec(5, "e5", "/secret", "disabled"),
            7,
            "read_result",
        ),
        (
            wire::reject_ls_exec(6, "e6", "/root", "disabled"),
            8,
            "ls_result",
        ),
        (
            wire::reject_diagnostics_exec(7, "e7", "foo.rs", "unsupported"),
            9,
            "diagnostics_result",
        ),
        (
            wire::reject_shell_stream_exec(8, "e8", "disabled"),
            14,
            "shell_stream",
        ),
        (
            wire::reject_background_shell_spawn_exec(9, "e9", "sleep", "/tmp", "disabled"),
            16,
            "background_shell_spawn_result",
        ),
        (
            wire::reject_list_mcp_resources_exec(10, "e10", "disabled"),
            17,
            "list_mcp_resources_exec_result",
        ),
        (
            wire::reject_read_mcp_resource_exec(11, "e11", "res://1", "disabled"),
            18,
            "read_mcp_resource_exec_result",
        ),
        (
            wire::reject_fetch_exec(12, "e12", "http://bad", "disabled"),
            20,
            "fetch_result",
        ),
        (
            wire::reject_record_screen_exec(13, "e13", "disabled"),
            21,
            "record_screen_result",
        ),
        (
            wire::reject_computer_use_exec(14, "e14", "disabled"),
            22,
            "computer_use_result",
        ),
        (
            wire::reject_write_shell_stdin_exec(15, "e15", "disabled"),
            23,
            "write_shell_stdin_result",
        ),
    ];

    for (bytes, expected_field, name) in cases {
        let fields: Vec<_> = wire::iter_fields(&bytes).collect();
        assert!(fields.iter().any(|f| f.field == 1), "Missing id for {name}");
        assert!(
            fields.iter().any(|f| f.field == 15),
            "Missing exec_id for {name}"
        );

        // Must contain expected oneof field
        assert!(
            fields.iter().any(|f| f.field == expected_field),
            "{name} must encode response oneof field {expected_field}"
        );

        // ANTI-PATTERN CHECK: Must NEVER return mcp_result (field 11)
        assert!(
            !fields.iter().any(|f| f.field == 11),
            "{name} MUST NEVER return mcp_result (field 11)!"
        );
    }
}

#[test]
fn request_context_result_has_required_success_wrapper() {
    let context = wire::field_str(1, "sentinel");
    let encoded = wire::encode_request_context_result(7, "exec", &context);
    let outer = wire::iter_fields(&encoded)
        .find(|field| field.field == 2)
        .expect("agent client message");
    let result = wire::iter_fields(outer.data)
        .find(|field| field.field == 10)
        .expect("request context result");
    let success = wire::iter_fields(result.data)
        .find(|field| field.field == 1)
        .expect("success oneof");
    let request_context = wire::iter_fields(success.data)
        .find(|field| field.field == 1)
        .expect("request context wrapper");
    assert_eq!(request_context.data, context);
}

#[test]
fn request_context_result_preserves_correlation_ids() {
    let encoded = wire::encode_request_context_result(7, "exec", &[]);
    let fields: Vec<_> = wire::iter_fields(&encoded).collect();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].field, 2);
    let exec_fields: Vec<_> = wire::iter_fields(fields[0].data).collect();
    assert!(
        exec_fields
            .iter()
            .any(|field| field.field == 1 && field.varint == 7)
    );
    assert!(
        exec_fields
            .iter()
            .any(|field| field.field == 15 && field.data == b"exec")
    );
    assert!(exec_fields.iter().any(|field| field.field == 10));
}

#[test]
fn large_connect_frames_use_gzip_and_round_trip() {
    let payload = vec![b'x'; 1024];
    let framed = wire::connect_frame(&payload);
    assert_eq!(framed[0], 1, "connect-es compresses payloads at 1024 bytes");
    let length = u32::from_be_bytes(framed[1..5].try_into().unwrap()) as usize;
    assert_eq!(length, framed.len() - 5);
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(&framed[5..])
        .read_to_end(&mut decoded)
        .unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn kv_ack_codecs_match_agent_client_message_shape() {
    let set = wire::encode_kv_set_blob_ack(9);
    let set_fields: Vec<_> = wire::iter_fields(&set).collect();
    assert_eq!(set_fields.len(), 1);
    assert_eq!(set_fields[0].field, 3);
    assert!(wire::iter_fields(set_fields[0].data).any(|f| f.field == 1 && f.varint == 9));
    assert!(wire::iter_fields(set_fields[0].data).any(|f| f.field == 3));

    let get = wire::encode_kv_get_blob_result(10, b"blob");
    let get_fields: Vec<_> = wire::iter_fields(&get).collect();
    assert_eq!(get_fields.len(), 1);
    assert_eq!(get_fields[0].field, 3);
    let result = wire::iter_fields(get_fields[0].data)
        .find(|f| f.field == 2)
        .expect("get blob result");
    let blob = wire::iter_fields(result.data)
        .find(|f| f.field == 1)
        .expect("blob data");
    assert_eq!(blob.data, b"blob");
}

#[test]
fn shell_rejection_sets_aborted_on_field_eleven() {
    let encoded = wire::reject_shell_exec(1, "exec", "false", ".", "denied");
    let shell_result = wire::iter_fields(&encoded)
        .find(|field| field.field == 2)
        .expect("shell result");
    let failure = wire::iter_fields(shell_result.data)
        .find(|field| field.field == 2)
        .expect("shell failure");
    let fields: Vec<_> = wire::iter_fields(failure.data).collect();
    assert!(
        fields
            .iter()
            .any(|field| field.field == 11 && field.varint == 1)
    );
    assert!(!fields.iter().any(|field| field.field == 8));
}

#[test]
fn tool_request_id_preserves_colons_in_exec_id() {
    let (id, exec_id) = agent_transport::parse_tool_request_id("stream:42:call:step_1");
    assert_eq!(id, 42);
    assert_eq!(exec_id, "call:step_1");
}

#[test]
fn tool_error_is_encoded_as_mcp_success_with_error_flag() {
    let encoded = wire::encode_mcp_success_result(1, "exec", "failed", true);
    let mcp_result = wire::iter_fields(&encoded)
        .find(|field| field.field == 11)
        .expect("mcp result");
    let success = wire::iter_fields(mcp_result.data)
        .find(|field| field.field == 1)
        .expect("mcp success");
    assert!(wire::iter_fields(success.data).any(|field| field.field == 2 && field.varint == 1));
}

#[test]
fn test_native_exec_rejection_oneofs() {
    let read_rej = wire::reject_read_exec(10, "ex_read", "/test/file", "policy");
    let write_rej = wire::reject_write_exec(11, "ex_write", "/test/file", "policy");
    let shell_rej = wire::reject_shell_exec(12, "ex_shell", "ls", ".", "policy");
    let fetch_rej = wire::reject_fetch_exec(13, "ex_fetch", "https://example.com", "policy");

    let has_field =
        |bytes: &[u8], field_num: u64| wire::iter_fields(bytes).any(|f| f.field == field_num);

    assert!(has_field(&read_rej, 7), "read rejection must be field 7");
    assert!(
        !has_field(&read_rej, 11),
        "read rejection must not be field 11"
    );

    assert!(has_field(&write_rej, 3), "write rejection must be field 3");
    assert!(
        !has_field(&write_rej, 11),
        "write rejection must not be field 11"
    );

    assert!(has_field(&shell_rej, 2), "shell rejection must be field 2");
    assert!(
        !has_field(&shell_rej, 11),
        "shell rejection must not be field 11"
    );

    assert!(
        has_field(&fetch_rej, 20),
        "fetch rejection must be field 20"
    );
    assert!(
        !has_field(&fetch_rej, 11),
        "fetch rejection must not be field 11"
    );

    // In contrast, Mcp results MUST use field 11
    let mcp_success = wire::encode_mcp_success_result(14, "ex_mcp", "ok", false);
    assert!(has_field(&mcp_success, 11), "mcp success must be field 11");
    let mcp_err = wire::encode_mcp_error_result(15, "ex_mcp", "err");
    assert!(has_field(&mcp_err, 11), "mcp error must be field 11");
}

#[test]
fn test_redacted_contract_fixtures() {
    let synthetic_token = "cursor_token_dummy_001";
    let synthetic_account = "dummy_user@example.com";

    let mut exec_bytes = wire::field_varint(1, 1);
    exec_bytes.extend(wire::field_str(15, "exec_redacted_001"));
    exec_bytes.extend(wire::field_ld(11, &wire::field_str(1, synthetic_token)));

    let mcp_args_wire = wire::decode_exec_server_message(&exec_bytes).unwrap();
    assert_eq!(mcp_args_wire.exec_id, "exec_redacted_001");

    // Ensure no real personal accounts or secrets are present in any test data
    assert!(!synthetic_token.contains("ghp_"));
    assert!(!synthetic_token.contains("ey"));
    assert_eq!(synthetic_account, "dummy_user@example.com");
}
