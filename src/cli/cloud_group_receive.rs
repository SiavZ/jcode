/// Called only after the ordinary receive entry point extracts the archive.
pub(super) fn receive(staging: tempfile::TempDir) -> Result<()> {
    receive_checked(staging, |swarm| {
        daemon_command("check_import", swarm).map(|_| ())
    })
}

fn receive_checked(
    staging: tempfile::TempDir,
    check_import: impl FnOnce(&serde_json::Value) -> Result<()>,
) -> Result<()> {
    let group: Group = read_json(&staging.path().join("group.json"))?;
    validate(&group, staging.path())?;
    if group.preview {
        let repo = root(&group)?
            .manifest
            .repo
            .as_ref()
            .context("preview repository missing")?;
        verify_received_repo(repo, staging.path(), None)?;
        println!("{}", serde_json::to_string(&receipt(&group)?)?);
        return Ok(());
    }
    let ids = group
        .members
        .iter()
        .map(|m| m.manifest.session_id.clone())
        .collect::<Vec<_>>();
    let _locks = lock_sessions(&ids)?;
    let manifest = &root(&group)?.manifest;
    let directory = inbox_dir()?.join(format!("{}.{}", group.coordinator, manifest.epoch));
    let installed = group_dir(&group.coordinator)?.join("received.json");
    let staged = directory.join("group.json");
    let mut replace_cancelled = false;
    for existing in [&installed, &staged] {
        if !existing.try_exists()? {
            continue;
        }
        let previous: Group = read_json(existing)?;
        if serde_json::to_vec(&previous)? == serde_json::to_vec(&group)? {
            println!("{}", serde_json::to_string(&receipt(&group)?)?);
            return Ok(());
        }
        let cancelled = staging.path().join("cancelled.json");
        if existing == &installed
            || !cancelled.try_exists()?
            || directory.join("manifest.json").try_exists()?
        {
            bail!("coordinated migration identity already exists with different contents");
        }
        let ids: Vec<String> = read_json(&cancelled)?;
        validate(&previous, &directory)?;
        let old: crate::server::GroupTransferBundle =
            serde_json::from_value(previous.swarm.clone())?;
        if previous.coordinator != group.coordinator
            || previous.preview
            || root(&previous)?.manifest.repo.as_ref().map(|r| &r.root)
                != manifest.repo.as_ref().map(|r| &r.root)
            || !ids.contains(&old.transfer_id)
            || group.swarm["transfer_id"] == old.transfer_id
            || previous.members.len() != group.members.len()
            || !previous.members.iter().all(|m| {
                group.members.iter().any(|n| {
                    m.manifest.session_id == n.manifest.session_id
                        && m.manifest.epoch == n.manifest.epoch
                        && m.manifest.source_host == n.manifest.source_host
                        && m.manifest.target_host == n.manifest.target_host
                })
            })
        {
            bail!("cannot replace unrelated coordinated migration staging");
        }
        replace_cancelled = true;
    }
    for member in &group.members {
        let id = &member.manifest.session_id;
        reject_member_return(id)?;
        check_destination(
            id,
            member.manifest.epoch,
            storage::read_session_lease(id).as_ref(),
        )?;
    }
    check_import(&group.swarm)?;
    let repo = manifest.repo.as_ref().context("group repository missing")?;
    replace::reject_owners(Path::new(&repo.root))?;
    verify_received_repo(repo, staging.path(), Some(&group.coordinator))?;
    if replace_cancelled {
        // Only retire the aborted archive after the replacement passed all checks.
        let retired = tempfile::tempdir_in(inbox_dir()?)?;
        std::fs::rename(&directory, retired.path().join("cancelled"))?;
    }
    std::fs::rename(staging.path(), &directory)?;
    println!("{}", serde_json::to_string(&receipt(&group)?)?);
    Ok(())
}

pub(super) fn activate(coordinator: &str, epoch: u64) -> Result<()> {
    checked_id(coordinator)?;
    let directory = inbox_dir()?.join(format!("{coordinator}.{epoch}"));
    let group: Group = read_json(&directory.join("group.json"))
        .context("group staging is missing; source ownership remains fenced, restore the staged archive before retrying")?;
    if group.preview {
        bail!("a preview cannot be activated");
    }
    if group.coordinator != coordinator || root(&group)?.manifest.epoch != epoch {
        bail!("group activation coordinator/epoch mismatch");
    }
    let ids = group
        .members
        .iter()
        .map(|m| m.manifest.session_id.clone())
        .collect::<Vec<_>>();
    let _locks = lock_sessions(&ids)?;
    // A cancelled upload can be replaced while we acquire the member locks.
    if serde_json::to_vec(&read_json::<Group>(&directory.join("group.json"))?)?
        != serde_json::to_vec(&group)?
    {
        bail!("group staging changed before activation");
    }
    validate(&group, &directory)?;
    let record = group_dir(coordinator)?.join("received.json");
    if record.exists() {
        let installed: Group = read_json(&record)?;
        if serde_json::to_vec(&installed)? != serde_json::to_vec(&group)? {
            bail!("destination group record does not match staged group");
        }
    }
    // Validate every account before touching any member. Credentials remain
    // outside the archive and are installed by the private SSH channel.
    for member in &group.members {
        let sess: session::Session = read_json(
            &directory
                .join("members")
                .join(&member.manifest.session_id)
                .join("session.json"),
        )?;
        if let Some(account) = &member.manifest.auth_account {
            let credentials =
                session_credentials(&sess)?.context("group member lost its OAuth route")?;
            if credentials.provider() != account.provider || credentials.label() != account.label {
                bail!("group member OAuth identity mismatch");
            }
        }
        if let Some(lease) = storage::read_session_lease(&sess.id) {
            if lease.epoch > member.manifest.epoch {
                bail!("destination member has a newer migration epoch");
            }
            if lease.epoch == member.manifest.epoch && lease.is_here() && !record.exists() {
                bail!("destination member is active without this group transaction");
            }
        }
    }
    if !record.exists() {
        let repo = root(&group)?
            .manifest
            .repo
            .as_ref()
            .context("group repository missing")?;
        restore_received_repo(
            repo,
            &directory,
            coordinator,
            |lease| {
                lease.away_host.as_deref() == Some("group-activation-pending")
                    && group.members.iter().any(|m| {
                        m.manifest.session_id == lease.session_id && m.manifest.epoch == lease.epoch
                    })
            },
            || {
                daemon_command("reserve", &group.swarm)?;
                for member in &group.members {
                    write_lease(&member_lease(
                        member,
                        Some("group-activation-pending".into()),
                    ))?;
                }
                Ok(())
            },
        )?;
        for member in &group.members {
            let stage = directory.join("members").join(&member.manifest.session_id);
            let mut sess: session::Session = read_json(&stage.join("session.json"))?;
            if member.todos_sha256.is_none() {
                let path = todo_file(&sess.id)?;
                if path.exists() {
                    std::fs::remove_file(path)?;
                }
            }
            record_transferred_accounts(&sess.id, &member.manifest.auth_accounts)?;
            lineage::bind_local_session(&mut sess, &member.manifest.auth_accounts)?;
            install_session(&sess, &stage)?;
        }
        if let Ok(limits) = std::fs::read(directory.join("limits.json")) {
            crate::usage::import_limits_snapshot(&limits);
        }
        import_group(&group.swarm)?;
        mark_members(&group)?;
        durable_json(&record, &group)?;
    }
    // This loop is intentionally restartable and never writes transcripts.
    // A member activated before a transport/process failure may have new turns.
    for member in &group.members {
        let lease = storage::read_session_lease(&member.manifest.session_id)
            .context("installed group member has no destination lease")?;
        if lease.epoch != member.manifest.epoch {
            bail!("destination group member epoch changed; refusing stale activation");
        }
        if !lease.is_here() {
            write_lease(&member_lease(member, None))?;
        }
    }
    eprintln!(
        "activated {} group members at coordinator {coordinator}",
        group.members.len()
    );
    Ok(())
}
