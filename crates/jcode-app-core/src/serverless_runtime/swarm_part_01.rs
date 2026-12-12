// Purpose: Preserve the swarm implementation in bounded source parts.
impl Endpoint {
    fn actions(&self) -> &'static [&'static str] {
        if self.launch.is_some() {
            &[
                "spawn",
                "stop",
                "list",
                "message",
                "status",
                "await_members",
            ]
        } else {
            &["list", "message", "status"]
        }
    }
    async fn install(self, registry: &Registry) {
        registry
            .register(
                "swarm".into(),
                Arc::new(HostedTool(Arc::new(self), CommunicateTool::new())),
            )
            .await;
    }
    fn check(&self, caller: &str, root: bool) -> Result<()> {
        ensure!(
            self.caller == caller
                && (caller == self.room.root
                    || (!root
                        && self
                            .room
                            .state
                            .lock()
                            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?
                            .active
                            .contains_key(caller))),
            "unauthorized swarm request"
        );
        Ok(())
    }
    pub(crate) async fn dispatch(&self, request: Request) -> Result<ServerEvent> {
        let id = request.id();
        let room = &self.room;
        match request {
            Request::CommSpawn {
                session_id,
                label,
                lane_id,
                initial_message,
                model,
                working_dir,
                ..
            } => {
                self.check(&session_id, true)?;
                ensure!(
                    model.is_none() && working_dir.is_none(),
                    "hosted workers inherit the current model and environment"
                );
                let new_session_id = self.spawn(
                    label.context("label required")?,
                    lane_id.context("lane required")?,
                    initial_message.as_deref().unwrap_or(""),
                )?;
                Ok(ServerEvent::CommSpawnResponse {
                    id,
                    session_id,
                    new_session_id,
                })
            }
            Request::CommList { session_id, .. } => {
                self.check(&session_id, false)?;
                let mut members = vec![AgentInfo {
                    session_id: room.root.clone(),
                    role: Some("coordinator".into()),
                    ..Default::default()
                }];
                members.extend(
                    room.state
                        .lock()
                        .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?
                        .saved
                        .members
                        .values()
                        .cloned(),
                );
                Ok(ServerEvent::CommMembers { id, members })
            }
            Request::CommStatus {
                session_id,
                target_session,
                ..
            } => {
                self.check(&session_id, false)?;
                let state = room
                    .state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
                let m = state
                    .saved
                    .members
                    .get(&target_session)
                    .context("unknown worker")?;
                let mut snapshot: crate::protocol::AgentStatusSnapshot =
                    serde_json::from_value(serde_json::to_value(m)?)?;
                snapshot.detail = m
                    .latest_completion_report
                    .clone()
                    .or_else(|| m.detail.clone());
                Ok(ServerEvent::CommStatusResponse { id, snapshot })
            }
            Request::CommStop {
                session_id,
                target_session,
                ..
            } => {
                self.check(&session_id, true)?;
                let state = room
                    .state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
                state
                    .active
                    .get(&target_session)
                    .context("unknown active worker")?
                    .cancel();
                Ok(ServerEvent::Done { id })
            }
            Request::CommMessage {
                from_session,
                to_session,
                message,
                to_swarm,
                channel,
                ..
            } => {
                self.check(&from_session, false)?;
                ensure!(
                    to_swarm.is_none() && channel.is_none() && message.len() <= 16384,
                    "only bounded direct messages supported"
                );
                let target = to_session.context("to_session required")?;
                let mut state = room
                    .state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
                let sender = if from_session == room.root {
                    "coordinator".to_owned()
                } else {
                    worker_name(
                        state
                            .saved
                            .members
                            .get(&from_session)
                            .context("unknown sender")?,
                    )
                };
                let text = format!("DM from {sender}: {message}");
                if target == room.root {
                    room.notify(&mut state, text);
                    room.save(&state)?;
                } else {
                    deliver(
                        &state
                            .queues
                            .get(&target)
                            .and_then(Weak::upgrade)
                            .context("worker not connected")?,
                        text,
                    );
                }
                Ok(ServerEvent::Done { id })
            }
            Request::CommAwaitMembers {
                session_id,
                session_ids,
                target_status,
                mode,
                timeout_secs,
                notify,
                wake,
                ..
            } => {
                self.check(&session_id, true)?;
                let mut state = room
                    .state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
                let map = &state.saved.members;
                ensure!(
                    session_ids.iter().all(|key| map.contains_key(key)),
                    "unknown worker"
                );
                let members: Vec<_> = map
                    .values()
                    .filter(|m| session_ids.is_empty() || session_ids.contains(&m.session_id))
                    .map(|m| {
                        let status = m.status.clone().unwrap_or_else(|| "unknown".into());
                        AwaitedMemberStatus {
                            session_id: m.session_id.clone(),
                            friendly_name: m.friendly_name.clone(),
                            done: target_status.contains(&status),
                            status,
                            completion_report: m.latest_completion_report.clone(),
                        }
                    })
                    .collect();
                let wait = Wait {
                    ids: members.iter().map(|m| m.session_id.clone()).collect(),
                    targets: target_status,
                    any: mode.as_deref() == Some("any"),
                    wake: wake || notify,
                };
                let completed = members.is_empty() || wait.satisfied(map);
                let mut summary = "Member status snapshot".to_owned();
                if !completed {
                    ensure!(state.saved.waits.len() < 32, "too many pending waits");
                    let key = uuid::Uuid::new_v4().to_string();
                    summary =
                        format!("Swarm wait {key} registered. Idle delivery is on the next turn.");
                    state.saved.waits.insert(key.clone(), wait);
                    room.save(&state)?;
                    let weak = Arc::downgrade(room);
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(
                            timeout_secs.unwrap_or(3600).min(3600),
                        ))
                        .await;
                        if let Some(room) = weak.upgrade() {
                            let Ok(mut state) = room.state.lock() else {
                                crate::logging::warn(
                                    "cannot expire swarm wait: state lock poisoned",
                                );
                                return;
                            };
                            if let Some(wait) = state.saved.waits.remove(&key) {
                                if wait.wake {
                                    room.notify(&mut state, format!("Swarm wait {key} timed out"));
                                }
                                if let Err(e) = room.save(&state) {
                                    crate::logging::warn(&format!(
                                        "swarm wait persistence failed: {e}"
                                    ));
                                }
                            }
                        }
                    });
                }
                Ok(ServerEvent::CommAwaitMembersResponse {
                    id,
                    completed,
                    members,
                    summary,
                    background_started: !completed,
                })
            }
            _ => bail!("unsupported hosted swarm request"),
        }
    }
    fn spawn(&self, label: String, lane: String, prompt: &str) -> Result<String> {
        let (ctx, provider) = self
            .launch
            .as_ref()
            .context("only a coordinator can spawn")?;
        let room = self.room.clone();
        let permit = room
            .limit
            .clone()
            .try_acquire_owned()
            .context("tenant worker limit reached")?;
        let child = format!("gateway-swarm:::{}", uuid::Uuid::new_v4());
        let binding = remote_exec::bind_swarm_child(&room.root, &child)?;
        let token = CancellationToken::new();
        let mut state = room
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        ensure!(
            !state
                .active
                .keys()
                .any(|key| state.saved.members[key].detail.as_ref() == Some(&lane)),
            "lane already active"
        );
        ensure!(
            state.saved.members.len() < 256,
            "session worker history limit reached"
        );
        let tasks = crate::todo::link_worker_lane(&room.root, &child, &lane)?;
        ensure!(!tasks.is_empty(), "empty worker lane");
        let input = format!(
            "You are worker {child} in lane {label}. Coordinator: {}. Only work on this lane. Return a completion report.\nTasks: {}\n{prompt}",
            room.root,
            serde_json::to_string(&tasks)?
        );
        state.saved.members.insert(
            child.clone(),
            AgentInfo {
                session_id: child.clone(),
                status: Some("running".into()),
                detail: Some(lane),
                task_label: Some(label),
                role: Some("agent".into()),
                is_headless: Some(true),
                report_back_to_session_id: Some(room.root.clone()),
                ..Default::default()
            },
        );
        if let Err(e) = room.save(&state) {
            state.saved.members.remove(&child);
            return Err(e);
        }
        state.active.insert(child.clone(), token.clone());
        drop(state);
        let ctx = ctx.clone();
        let provider = provider.fork();
        let id = child.clone();
        tokio::spawn(async move {
            use futures::FutureExt;
            let (_binding, _permit) = (binding, permit);
            let work = async {
                let registry = serverless_registry(provider.clone()).await;
                Endpoint {
                    room: room.clone(),
                    caller: id.clone(),
                    launch: None,
                }
                .install(&registry)
                .await;
                let mut session = Session::create(None, None);
                session.id = id.clone();
                session.model = Some(provider.model());
                session.reasoning_effort = provider.reasoning_effort();
                session.tool_restriction =
                    crate::tool::policy::inherited_tool_restriction(&room.root);
                // Do not grant ambient gateway tools or access to host history.
                let allowed = [
                    "read",
                    "agentgrep",
                    "edit",
                    "write",
                    "apply_patch",
                    "bash",
                    "swarm",
                    "todo",
                    "env",
                    "bg",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect();
                let mut agent = Agent::new_with_session(provider, registry, session, Some(allowed));
                crate::tool::restrict_swarm_child(&room.root, &id)?;
                room.attach(&id, agent.soft_interrupt_queue())?;
                agent.run_once_capture(&input).await
            };
            let metered = jcode_serverless::gateway::meter_worker(&ctx, work);
            let (status, report) = tokio::select! {
                biased;
                _=token.cancelled()=>("stopped",String::new()),
                _=tokio::time::sleep(Duration::from_secs(3600))=>("failed","worker timed out".into()),
                result=std::panic::AssertUnwindSafe(metered).catch_unwind()=>match result {
                    Ok(Ok(text))=>("completed",text),
                    Ok(Err(e))=>("failed",e.to_string()),
                    Err(_)=>("failed","worker panicked".into()),
                }
            };
            if let Err(e) = room.finish(&id, status, report) {
                crate::logging::warn(&format!("gateway worker status persistence failed: {e}"));
            }
        });
        Ok(child)
    }
}
