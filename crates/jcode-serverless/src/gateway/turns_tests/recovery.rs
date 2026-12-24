// Purpose: Test boot recovery, checkpoint decoding, unreadable transcripts and session leases.
// Invariants: A recovered turn runs at most once and never overwrites a transcript it cannot read.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns_tests/recovery.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn boot_never_dispatches_a_legacy_credential_paste() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let mut cp = checkpoint();
    cp.prompt = "hf_0123456789abcdefghijklmnop".into();
    store_checkpoint(&ctx, &cp).unwrap();
    let metrics = recovery_metrics(root.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    let error = resume_checkpoint(ctx, cp, &executor, None, &metrics)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("/login key"));
    assert!(!error.to_string().contains("hf_"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
}

#[tokio::test]
async fn boot_honors_stop_for_the_original_turn_before_admission() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    let metrics = recovery_metrics(root.path());
    let registry = metrics.lock().unwrap().cancellations.clone();
    registry
        .cancel("test-tenant", "session", "original-turn")
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let admission: TurnAdmission = Arc::new(|_, _| panic!("cancelled before admission"));
    let executor = successful_executor(calls.clone());
    let error = resume_checkpoint(ctx, cp, &executor, Some(&admission), &metrics)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("cancelled"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(registry.working_sessions().is_empty());
    assert_eq!(metrics.lock().unwrap().active_turns, 0);
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
}

#[test]
fn transcript_loading_only_defaults_when_the_file_is_missing() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    assert!(load_transcript(&ctx, "session").unwrap().turns.is_empty());
    ctx.store()
        .write_scoped("sessions/session.json", b"not json")
        .unwrap();
    assert!(load_transcript(&ctx, "session").is_err());
    std::fs::remove_file(ctx.store().resolve("sessions/session.json").unwrap()).unwrap();
    std::fs::create_dir(ctx.store().resolve("sessions/session.json").unwrap()).unwrap();
    assert!(load_transcript(&ctx, "session").is_err());
}

#[test]
fn positional_session_upload_cannot_supply_a_response_receipt() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let data = br#"[[{"prompt":"old","response":"reply"}],"t",null,"native",null,null,{"input_tokens":999}]"#;
    ctx.store()
        .write_scoped("sessions/session.json", data)
        .unwrap();
    let transcript = load_transcript(&ctx, "session").unwrap();
    assert_eq!(transcript.last_response_usage, None);
    assert!(
        serde_json::from_str::<StoredTranscript>(
            r#"{"turns":[],"last_response_usage":[1,2,3,4,true]}"#
        )
        .is_err()
    );
}

#[tokio::test]
async fn recovery_failure_cannot_redispatch_and_preserves_transcript() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    let original = br#"{"turns":[{"prompt":"old","response":"keep me"}]}"#;
    ctx.store()
        .write_scoped("sessions/session.json", original)
        .unwrap();
    let executor: TurnExecutor =
        Arc::new(|_, _, _| Box::pin(async { anyhow::bail!("upstream unavailable") }));
    assert!(
        resume_checkpoint(
            ctx.clone(),
            cp.clone(),
            &executor,
            None,
            &recovery_metrics(root.path())
        )
        .await
        .is_err()
    );
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(
        resume_checkpoint(
            ctx.clone(),
            cp,
            &successful_executor(calls.clone()),
            None,
            &recovery_metrics(root.path())
        )
        .await
        .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        ctx.store().read_scoped("sessions/session.json").unwrap(),
        original
    );
}

#[tokio::test]
async fn recovery_refuses_to_overwrite_a_corrupt_transcript_or_execute_again() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    ctx.store()
        .write_scoped("sessions/session.json", b"corrupt but recoverable")
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    assert!(
        resume_checkpoint(
            ctx.clone(),
            cp,
            &executor,
            None,
            &recovery_metrics(root.path())
        )
        .await
        .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(scan_inflight_checkpoints(root.path()).len(), 1);
    assert_eq!(
        ctx.store().read_scoped("sessions/session.json").unwrap(),
        b"corrupt but recoverable"
    );
}

#[tokio::test]
async fn recovery_clears_checkpoint_only_after_appending_the_result() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    let executor = successful_executor(Arc::new(AtomicUsize::new(0)));
    resume_checkpoint(
        ctx.clone(),
        cp,
        &executor,
        None,
        &recovery_metrics(root.path()),
    )
    .await
    .unwrap();
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
    let saved = load_transcript(&ctx, "session").unwrap();
    assert_eq!(saved.turns.len(), 1);
    assert_eq!(saved.turns[0].response, "answer");
}

#[tokio::test]
async fn recovery_preserves_native_request_and_commits_native_result() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let native = serde_json::json!({
        "allow_account_failover": false,
        "history": [
            {"role":"user", "content":[{"type":"text", "text":"first"}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"call", "name":"read", "input":{"file_path":"image.png"}}]},
            {"role":"user", "content":[{"type":"tool_result", "tool_use_id":"call", "content":"exact output"}]}
        ],
        "system": "tenant-only override",
        "current_message": {"role":"user", "content":[{"type":"image", "media_type":"image/png", "data":"original-base64"}]}
    });
    let mut cp = checkpoint();
    cp.context = Some(serde_json::from_value(native.clone()).unwrap());
    store_checkpoint(&ctx, &cp).unwrap();
    let recovered = scan_inflight_checkpoints(root.path()).pop().unwrap();
    let expected = serde_json::to_value(&cp.context).unwrap();
    let executor: TurnExecutor = Arc::new(move |ctx, sid, req| {
        assert_eq!(ctx.tenant_id().as_key(), "test-tenant");
        assert_eq!(sid, "session");
        assert_eq!(serde_json::to_value(&req.context).unwrap(), expected);
        Box::pin(async move {
            Ok(TurnResult {
                usage: None,
                served_account: None,
                response: "native answer".into(),
                context: req.context,
            })
        })
    });
    resume_checkpoint(
        ctx.clone(),
        recovered,
        &executor,
        None,
        &recovery_metrics(root.path()),
    )
    .await
    .unwrap();
    let saved = load_transcript(&ctx, "session").unwrap();
    let baseline = saved.relay_history.as_ref().unwrap();
    assert_eq!(baseline.len(), 5);
    assert_eq!(baseline[3], native["current_message"]);
    assert_eq!(baseline[4]["role"], "assistant");
    assert_eq!(baseline[4]["content"][0]["text"], "native answer");
    assert_eq!(serde_json::to_value(saved.context).unwrap(), native);
    assert_eq!(saved.turns[0].response, "native answer");
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
}

#[test]
fn old_prompt_only_requests_and_checkpoints_still_decode() {
    let request: TurnRequest =
        serde_json::from_value(serde_json::json!({"prompt":"legacy"})).unwrap();
    assert!(request.context.is_none());
    let mut value = serde_json::to_value(checkpoint()).unwrap();
    value.as_object_mut().unwrap().remove("context");
    let object = value.as_object_mut().unwrap();
    assert!(object.remove("in_flight").is_none());
    let legacy = object.remove("unfinished").unwrap();
    object.insert("in_flight".into(), legacy);
    object.remove("pending_dispatch");
    object.remove("pending_turn_id");
    let checkpoint: TurnCheckpoint = serde_json::from_value(value).unwrap();
    assert!(checkpoint.context.is_none());
    assert!(!checkpoint.can_dispatch());
}

#[tokio::test]
async fn boot_dispatch_requires_the_current_unclaimed_queue_entry_and_lease() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    let lease = handoff::Lease::acquire(&ctx, "session").unwrap().unwrap();
    assert!(
        resume_checkpoint(
            ctx.clone(),
            cp.clone(),
            &executor,
            None,
            &recovery_metrics(root.path())
        )
        .await
        .is_err()
    );
    drop(lease);
    assert!(
        resume_checkpoint(
            ctx.clone(),
            checkpoint(),
            &executor,
            None,
            &recovery_metrics(root.path())
        )
        .await
        .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(scan_inflight_checkpoints(root.path()).len(), 1);
    // Simulate a crash immediately after permission to execute was consumed.
    seal_dispatch(&ctx, &cp, true).unwrap();
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
    assert!(
        resume_checkpoint(ctx, cp, &executor, None, &recovery_metrics(root.path()))
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn recovery_rejects_foreign_and_completed_checkpoints_before_execution() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    let mut foreign = checkpoint();
    foreign.tenant_id = "other".into();
    assert!(store_checkpoint(&ctx, &foreign).is_err());
    let mut completed = checkpoint();
    completed.in_flight = false;
    for cp in [foreign, completed] {
        assert!(
            resume_checkpoint(
                ctx.clone(),
                cp,
                &executor,
                None,
                &recovery_metrics(root.path())
            )
            .await
            .is_err()
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!ctx.store().root().exists());
}

#[tokio::test]
async fn lease_rejects_foreign_receipts_without_consuming_even_expired_state() {
    let root = tempfile::tempdir().unwrap();
    let a = context(root.path());
    let b = TenantContext::remote(
        TenantId::remote("other").unwrap(),
        root.path(),
        "unused",
        SecretString::new("fixture"),
    )
    .unwrap();
    let request: TurnRequest = serde_json::from_str(r#"{"prompt":"hello"}"#).unwrap();
    let lease_a = handoff::Lease::acquire(&a, "shared").unwrap().unwrap();
    let lease_b = handoff::Lease::acquire(&b, "shared").unwrap().unwrap();
    let secret = serde_json::json!({"owner":"a"});
    let body = serde_json::to_vec(&request).unwrap();
    let token = lease_a
        .publish("turn", &request, &body, secret.clone(), None)
        .await
        .unwrap();
    let resume = Some((token.as_str(), body.as_slice()));
    let path = "handoffs/shared.json";
    let bytes = a.store().read_scoped(path).unwrap();
    b.store().replace_scoped(path, &bytes).unwrap();
    assert!(lease_b.admit("turn", resume).await.is_err());
    assert_eq!(b.store().read_scoped(path).unwrap(), bytes);
    let mut stale: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    stale["expires"] = 0.into();
    let stale = serde_json::to_vec(&stale).unwrap();
    b.store().replace_scoped(path, &stale).unwrap();
    assert!(lease_b.admit("new", None).await.is_err());
    assert_eq!(b.store().read_scoped(path).unwrap(), stale);
    assert_eq!(
        lease_a.admit("turn", resume).await.unwrap().unwrap().state,
        secret
    );
    assert!(lease_a.admit("turn", resume).await.is_err());
}

#[test]
fn recovery_inventory_requires_matching_directory_and_filename() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let cp = checkpoint();
    let bytes = serde_json::to_vec(&cp).unwrap();
    let other =
        crate::TenantStore::for_tenant(root.path(), TenantId::remote("other").unwrap()).unwrap();
    other
        .write_scoped("sessions/session.checkpoint.json", &bytes)
        .unwrap();
    ctx.store()
        .write_scoped("sessions/other.checkpoint.json", &bytes)
        .unwrap();
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
    store_checkpoint(&ctx, &cp).unwrap();
    assert_eq!(scan_inflight_checkpoints(root.path()).len(), 1);
}
