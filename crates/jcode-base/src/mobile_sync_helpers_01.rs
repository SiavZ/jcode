// Purpose: Keep mobile sync helpers in bounded source units.


async fn sync_pass(client: &reqwest::Client, reconcile: bool) -> Result<SyncReport> {
    let mut queue = SyncTiming::new("queue_wait");
    let _pass = SYNC_PASS.lock().await;
    queue.outcome = "acquired";
    drop(queue);
    let mut timing = SyncTiming::new(if reconcile {
        "pass_reconcile"
    } else {
        "pass_incremental"
    });
    timing.outcome = "error";
    // Keep the parsed inventory shared across unchanged passes and fences.
    let state = load_state_snapshot();
    if !state.enabled {
        timing.outcome = "skipped_disabled";
        return Ok(SyncReport::default());
    }
    let api_key = crate::subscription_catalog::configured_api_key().with_context(|| {
        timing.outcome = "missing_account";
        "mobile sync needs a Jcode account: run `jcode account login`"
    })?;
    let api_base = subscription_api::configured_api_base();
    let mut credential_hash = std::collections::hash_map::DefaultHasher::new();
    api_key.hash(&mut credential_hash);
    let scope = (
        storage::jcode_dir()?,
        state.generation,
        api_base.clone(),
        credential_hash.finish(),
    );
    let mut failures = FAILURE_BACKOFF
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .filter(|cache| cache.scope == scope)
        .unwrap_or_else(|| FailureBackoff {
            scope,
            ..Default::default()
        });
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let since = now_ms.saturating_sub(BACKFILL_WINDOW.as_millis() as u64);
    let host = host_name();
    let source = session_source();
    let mut report = SyncReport::default();
    let mut candidates = if reconcile {
        candidate_sessions(since)?
    } else {
        Vec::new()
    };
    let dirty = std::mem::take(&mut *DIRTY_SESSIONS.lock().unwrap_or_else(|e| e.into_inner()));
    let mut pending = dirty.clone();
    if reconcile {
        pending.extend(failures.sessions.keys().cloned());
    }
    for id in &pending {
        if valid_session_id(id) && !candidates.iter().any(|(candidate, _, _)| candidate == id) {
            let path = storage::jcode_dir()?
                .join("sessions")
                .join(format!("{id}.json"));
            candidates.push((id.clone(), path.clone(), session_mtime_ms(&path)));
        }
    }
    candidates.sort_by_key(|(id, _, _)| !dirty.contains(id));

    let candidate_count = candidates.len();
    let mut unchanged_count = 0;
    let mut updates = BTreeMap::new();
    let mut candidates = candidates.into_iter();
    while let Some((id, path, mtime)) = candidates.next() {
        if !valid_session_id(&id) {
            continue;
        }
        // No previous upload means a new session, not an error.
        let progress = state
            .sessions
            .get(&id)
            .cloned()
            .unwrap_or_else(SessionProgress::default);
        let revision = session_revision(&path);
        if failures.deferred(&id, revision, dirty.contains(&id), Instant::now()) {
            unchanged_count += 1;
            continue;
        }
        if progress.wire_version == WIRE_VERSION
            && progress.revision == Some(revision)
            && !dirty.contains(&id)
        {
            unchanged_count += 1;
            continue;
        }
        // Unchanged candidates cannot upload or mutate progress. Do not reload
        // the entire state for each one. Keep uncached generation fences for
        // changed sessions and, crucially, immediately before every request.
        let mut upload_timing = SyncTiming::new("upload");
        if !sync_still_enabled(state.generation) {
            upload_timing.outcome = "skipped_disabled";
            break;
        }
        let session = match Session::load_from_path(&path) {
            Ok(s) => s,
            Err(_) => {
                upload_timing.outcome = "load_error";
                failures.failed(&id, revision, Instant::now());
                continue;
            }
        };
        if session.is_debug || session.messages.is_empty() {
            failures.sessions.remove(&id);
            upload_timing.outcome = "skipped_empty_or_debug";
            updates.insert(
                id,
                SessionProgress {
                    wire_version: WIRE_VERSION,
                    uploaded: progress.uploaded,
                    mtime_ms: mtime,
                    revision: Some(revision),
                    fingerprint: progress.fingerprint,
                },
            );
            continue;
        }
        let (messages, fingerprint) = incremental_messages(&session, &progress);
        let todo_title = crate::todo::load_session_title(&session.id);
        let title = synced_session_title(&session, todo_title.as_deref());
        let transcript_bytes = std::fs::metadata(&path)
            .map_or_else(|error| { if error.kind() != std::io::ErrorKind::NotFound { crate::logging::warn(&format!("Sync transcript metadata unavailable: {error}")); } None }, Some)
            .map(|m| m.len())
            .filter(|b| *b > 0);
        let edit_stats = local_edit_stats(&path, &id);
        let todos = crate::todo::load_todos(&session.id).map_or_else(|error| { crate::logging::warn(&format!("Sync todo snapshot unavailable: {error}")); None }, Some);
        let mut ok = true;
        // Always send at least one request so metadata (title, updated_at) refreshes.
        let chunks: Vec<&[WireMessage]> = if messages.is_empty() {
            vec![&[]]
        } else {
            message_chunks(&messages)
        };
        for chunk in chunks {
            if !sync_still_enabled(state.generation) {
                upload_timing.outcome = "skipped_disabled";
                ok = false;
                break;
            }
            let body = UploadBody {
                title,
                source,
                host: host.clone(),
                cwd: session.working_dir.as_deref(),
                model: session.model.as_deref(),
                created_at: session.created_at.to_rfc3339(),
                updated_at: session.updated_at.to_rfc3339(),
                transcript_bytes,
                edit_stats: edit_stats.clone(),
                todos: todos.as_deref(),
                messages: chunk,
            };
            if upload(client, &api_base, &api_key, &id, &body)
                .await
                .is_err()
            {
                upload_timing.outcome = "error";
                report.errors += 1;
                ok = false;
                break;
            }
            report.messages_uploaded += chunk.len();
        }
        if ok {
            failures.sessions.remove(&id);
            upload_timing.outcome = "success";
            report.sessions_uploaded += 1;
            updates.insert(
                id,
                SessionProgress {
                    wire_version: WIRE_VERSION,
                    uploaded: session.messages.len(),
                    mtime_ms: mtime,
                    revision: Some(revision),
                    fingerprint: Some(fingerprint),
                },
            );
        } else if upload_timing.outcome == "error" {
            failures.failed(&id, revision, Instant::now());
        } else {
            // A generation fence is not an upload failure. Preserve fresh work.
            mark_dirty(&id);
        }
        if reconcile
            && !DIRTY_SESSIONS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        {
            // Finish this session, commit its progress, then let the event pass
            // handle fresh saves. Unvisited backlog remains discoverable on the
            // next periodic reconciliation. Preserve any consumed dirty hints.
            for (id, _, _) in candidates {
                if dirty.contains(&id) {
                    mark_dirty(&id);
                }
            }
            break;
        }
    }
    // Merge under a cross-process lock, never write a stale enabled flag or
    // overwrite another process's unrelated session progress.
    let mut commit = SyncTiming::new("progress_commit");
    *FAILURE_BACKOFF.lock().unwrap_or_else(|e| e.into_inner()) = Some(failures);
    commit.outcome = "error";
    commit_progress(state.generation, &updates)?;
    commit.outcome = if updates.is_empty() {
        "skipped_unchanged"
    } else {
        "success"
    };
    crate::logging::info(&format!(
        "mobile_sync candidates={candidate_count} unchanged={unchanged_count} progress_updates={}",
        updates.len()
    ));
    timing.outcome = if report.errors == 0 {
        "success"
    } else {
        "partial_failure"
    };
    Ok(report)
}


/// Delete everything this account has stored for mobile.
pub async fn wipe_remote(client: &reqwest::Client) -> Result<()> {
    let mut timing = SyncTiming::new("http_wipe");
    timing.outcome = "error";
    let api_key = crate::subscription_catalog::configured_api_key()
        .context("no Jcode account credential is configured")?;
    let url = format!(
        "{}/mobile/sessions",
        subscription_api::configured_api_base().trim_end_matches('/')
    );
    let response = client
        .delete(url)
        .bearer_auth(api_key)
        .timeout(Duration::from_secs(30))
        .send()
        .await?;
    if !response.status().is_success() {
        timing.outcome = "http_error";
        anyhow::bail!("server returned {}", response.status());
    }
    timing.outcome = "success";
    Ok(())
}


/// Background loop used by the jcode server daemon.
/// Match `RecentSessionMetadata::display_title` precedence:
/// custom_title -> saved save_label -> todo plan title -> generated/prompt title.
fn synced_session_title<'a>(session: &'a Session, todo_title: Option<&'a str>) -> Option<&'a str> {
    let non_empty = |value: &'a str| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    };
    session
        .custom_title
        .as_deref()
        .and_then(non_empty)
        .or_else(|| {
            session
                .saved
                .then(|| session.save_label.as_deref().and_then(non_empty))
                .flatten()
        })
        .or_else(|| todo_title.and_then(non_empty))
        .or_else(|| session.title.as_deref().and_then(non_empty))
}
