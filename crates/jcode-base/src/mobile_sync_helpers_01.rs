// Purpose: Keep mobile sync helpers in bounded source units.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionRevision {
    transcript: [u64; 4],
    todos: Option<[u64; 4]>,
}

impl SessionRevision {
    fn mtime_ms(self) -> u64 {
        let [snapshot, _, journal, _] = self.transcript;
        let [todos, _, plan, _] = self.todos.unwrap_or([0; 4]);
        snapshot.max(journal).max(todos).max(plan) / 1_000_000
    }
}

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
    let mut state = load_state_snapshot();
    if !state.enabled {
        timing.outcome = "skipped_disabled";
        return Ok(SyncReport::default());
    }
    let api_key = crate::subscription_catalog::configured_api_key().with_context(|| {
        timing.outcome = "missing_account";
        "mobile sync needs a Jcode account: run `jcode account login`"
    })?;
    let api_base = subscription_api::configured_api_base();
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(&api_base)
        .chain_update([0])
        .chain_update(&api_key)
        .finalize();
    let destination = format!("{digest:x}");
    if state.destination.as_ref() != Some(&destination) {
        // Fence in-flight commits from the old destination, including legacy unscoped progress.
        let _lock = state_lock()?;
        let mut current = load_state();
        if !current.enabled || current.generation != state.generation {
            timing.outcome = "skipped_disabled";
            return Ok(SyncReport::default());
        }
        current.generation = current.generation.wrapping_add(1);
        current.destination = Some(destination);
        current.sessions.clear();
        storage::write_json_secret(&state_path()?, &current)?;
        state = Arc::new(current);
    }
    let scope = (storage::jcode_dir()?, state.generation);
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
    let dirty = std::mem::take(&mut *DIRTY_SESSIONS.lock().unwrap_or_else(|e| e.into_inner()));
    let mut pending = dirty.clone();
    if reconcile {
        pending.extend(failures.sessions.keys().cloned());
    }
    let mut candidates = if reconcile {
        candidate_sessions(since, &mut pending, &mut report).inspect_err(|_| {
            for id in &dirty {
                mark_dirty(id);
            }
        })?
    } else {
        Vec::new()
    };
    for id in pending {
        let path = crate::session::session_path(&id)?;
        match session_revision(&path) {
            Ok(revision) => candidates.push((id, path, revision)),
            Err(_) => {
                failures.sessions.remove(&id);
                report.errors += 1;
            }
        }
    }
    candidates.sort_by_key(|(id, _, _)| !dirty.contains(id));

    let candidate_count = candidates.len();
    let mut unchanged_count = 0;
    let mut updates = BTreeMap::new();
    let mut candidates = candidates.into_iter();
    while let Some((id, path, revision)) = candidates.next() {
        // No previous upload means a new session, not an error.
        let progress = state
            .sessions
            .get(&id)
            .cloned()
            .unwrap_or_else(SessionProgress::default);
        let mtime = revision.mtime_ms();
        if failures.deferred(&id, revision, dirty.contains(&id), Instant::now()) {
            // A skipped unreadable transcript still makes this reconciliation incomplete.
            report.errors += usize::from(failures.sessions[&id].read_error);
            unchanged_count += 1;
            continue;
        }
        if progress.wire_version == WIRE_VERSION
            && progress.revision == Some(revision.transcript)
            && progress.todo_revision == revision.todos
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
                report.errors += 1;
                failures.failed(&id, revision, Instant::now(), true);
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
                    revision: Some(revision.transcript),
                    todo_revision: revision.todos,
                    fingerprint: progress.fingerprint,
                },
            );
            continue;
        }
        let (todos, todo_title) = match crate::todo::load_for_mobile_sync(&id) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                upload_timing.outcome = "load_error";
                report.errors += 1;
                failures.failed(&id, revision, Instant::now(), true);
                continue;
            }
        };
        let (messages, fingerprint) = incremental_messages(&session, &progress);
        let title = synced_session_title(&session, todo_title.as_deref());
        let snapshot_len = revision.transcript[1] ^ SNAPSHOT_EPOCH;
        let transcript_bytes = (snapshot_len > 0).then_some(snapshot_len);
        let edit_stats = local_edit_stats(&path, &id);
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
                todos: Some(&todos),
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
                    revision: Some(revision.transcript),
                    todo_revision: revision.todos,
                    fingerprint: Some(fingerprint),
                },
            );
        } else if upload_timing.outcome == "error" {
            failures.failed(&id, revision, Instant::now(), false);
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
