// Purpose: Preserve the swarm implementation in bounded source parts.
impl Endpoint {
    fn coordinator(
        room: Arc<Room>,
        ctx: TenantContext,
        provider: Arc<dyn Provider>,
        queue: SoftInterruptQueue,
    ) -> Result<Self> {
        room.attach(&room.root, queue.clone())?;
        Ok(Self {
            caller: room.root.clone(),
            room,
            launch: Some(Coordinator {
                ctx,
                provider,
                vault_sync: jcode_serverless::gateway::LiveVaultSync::capture(),
                queue,
            }),
        })
    }

    fn current_coordinator(&self, state: &State) -> bool {
        self.launch
            .as_ref()
            .is_some_and(|coordinator| state.attached(&self.room.root, &coordinator.queue))
    }

    pub(super) fn active_workers_for_root(&self) -> Option<usize> {
        let state = match self.room.state.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::WouldBlock) => return None,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                crate::logging::debug("Skipping worker count: swarm lock poisoned");
                return None;
            }
        };
        self.current_coordinator(&state)
            .then_some(state.active.len())
    }

    // The bus is process-wide. Only show events from active members of this
    // authenticated room. Late results must not clear a newer tool's intent.
    pub(super) fn tool_activity(&self, event: &crate::bus::ToolEvent) -> bool {
        let mut state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if !self.current_coordinator(&state) || !state.active.contains_key(&event.session_id) {
            return false;
        }
        if matches!(event.status, crate::bus::ToolStatus::Running) {
            let intent = event
                .intent
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&event.tool_name)
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            state.activity.insert(
                event.session_id.clone(),
                WorkerActivity {
                    call_id: event.tool_call_id.clone(),
                    tool: event.tool_name.clone(),
                    intent,
                },
            );
            true
        } else if state
            .activity
            .get(&event.session_id)
            .is_some_and(|a| a.call_id == event.tool_call_id)
        {
            state.activity.remove(&event.session_id);
            true
        } else {
            false
        }
    }

    pub(super) fn clear_activity(&self) {
        let mut state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.current_coordinator(&state) {
            state.activity.clear();
        }
    }

    pub(super) fn statuses(&self) -> BTreeMap<String, String> {
        let state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .saved
            .members
            .iter()
            .filter_map(|(id, m)| {
                let mut status = m.status.clone()?;
                if status == "running"
                    && let Some(activity) = state.activity.get(id)
                {
                    status = format!("running:{}", activity.intent);
                }
                Some((id.clone(), status))
            })
            .collect()
    }

    pub(super) fn live_statuses(&self) -> BTreeMap<String, crate::protocol::SwarmLiveStatus> {
        let state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if !self.current_coordinator(&state) {
            return BTreeMap::new();
        }
        state
            .live
            .iter()
            .map(|(id, status)| {
                let mut live = status.snapshot();
                if let Some(activity) = state.activity.get(id) {
                    live.phase = "running_tool".into();
                    live.tool_name = Some(activity.tool.clone());
                    if activity.intent != activity.tool {
                        live.tool_intent = Some(activity.intent.clone());
                    }
                }
                (id.clone(), live)
            })
            .collect()
    }

    // Only an attached coordinator may dispatch. Never keep the gateway lease
    // or provider alive while idle. Re-read on attach, worker saves and exits.
    fn schedule_lanes(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let spawn_lock = self.room.spawn_lock.clone();
        let mut rescan = self.room.rescan.subscribe();
        tokio::spawn(async move {
            loop {
                let queued = {
                    // Waiting behind a worker save must not keep an ended
                    // coordinator alive long enough to dispatch another lane.
                    let _guard = spawn_lock.lock().await;
                    let Some(endpoint) = weak.upgrade() else {
                        break;
                    };
                    if endpoint.check(&endpoint.caller, true).is_err() {
                        break;
                    }
                    endpoint.dispatch_ready()
                };
                tokio::select! {
                    result = rescan.changed() => if result.is_err() { break },
                    // Another room can free a tenant slot, without notifying us.
                    _ = tokio::time::sleep(Duration::from_secs(2)), if queued => (),
                }
            }
        });
    }

    fn dispatch_ready(&self) -> bool {
        let Ok(todos) = crate::todo::load_todos(&self.room.root) else {
            return false;
        };
        let mut retry = false;
        for lane in crate::server::lane_dispatch::dispatchable_lanes(&todos) {
            if self.room.limit.available_permits() == 0 {
                return true;
            }
            let label = todos
                .iter()
                .find(|t| crate::todo::stages::lane_id(t) == lane)
                .and_then(crate::todo::stages::lane_group)
                .unwrap_or_else(|| lane.clone());
            if let Err(e) = self.spawn(label, lane.clone(), "") {
                crate::logging::warn(&format!("gateway lane {lane} dispatch failed: {e}"));
                retry = true;
            }
        }
        retry
    }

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
    async fn install(self, registry: &Registry) -> Arc<Self> {
        let endpoint = Arc::new(self);
        if let Some(todo) = registry.unregister("todo").await {
            registry
                .register(
                    "todo".into(),
                    Arc::new(HostedTodo(Arc::downgrade(&endpoint), todo)),
                )
                .await;
        }
        registry
            .register(
                "swarm".into(),
                Arc::new(HostedTool(
                    Arc::downgrade(&endpoint),
                    CommunicateTool::new(),
                    endpoint.actions(),
                )),
            )
            .await;
        endpoint
    }
    fn check(&self, caller: &str, root: bool) -> Result<()> {
        let state = self
            .room
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        ensure!(
            self.caller == caller
                && ((caller == self.room.root && self.current_coordinator(&state))
                    || (!root
                        && state
                            .active
                            .get(caller)
                            .is_some_and(|token| !token.is_cancelled()))),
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
                ensure!(model.is_none() && working_dir.is_none(), SPAWN_INHERITANCE);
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
                let state = room
                    .state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
                members.extend(state.saved.members.values().map(|m| state.member_info(m)));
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
                    serde_json::from_value(serde_json::to_value(state.member_info(m))?)?;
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
                let wait = Wait::new(
                    session_ids,
                    target_status,
                    mode.as_deref() == Some("any"),
                    wake || notify,
                );
                room.await_members(id, wait, timeout_secs)
            }
            _ => bail!("unsupported hosted swarm request"),
        }
    }
    fn spawn(&self, label: String, lane: String, prompt: &str) -> Result<String> {
        let coordinator = self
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
        ensure!(self.current_coordinator(&state), "swarm turn ended");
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
        let mut todos = crate::todo::load_todos(&room.root)?;
        // A manual retry can name an existing lane after it finished. Linking
        // alone would return its historical tasks even if none are open.
        ensure!(
            crate::server::swarm_todo_link::apply_assignment(&mut todos, &lane, "", &child),
            "worker lane has no open tasks"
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
        if let Err(e) = crate::todo::save_todos(&room.root, &todos) {
            state.saved.members.remove(&child);
            room.save(&state)?;
            return Err(e);
        }
        // A saved lane may launch before the coordinator's first inference.
        // Failure now cannot safely authorize replay of the original prompt.
        coordinator.vault_sync.worker_dispatched();
        state.active.insert(child.clone(), token.clone());
        let live = Arc::new(crate::server::CaptureStatus::new());
        state.live.insert(child.clone(), live.clone());
        // An implicit room-wide wait may be watching for a new running
        // worker. Only resolve after the assignment is committed. A notice
        // write failure must not turn a committed launch into a retry.
        if room.resolve_waits(&mut state)
            && let Err(e) = room.save(&state)
        {
            crate::logging::warn(&format!("swarm wait persistence failed: {e}"));
        }
        drop(state);
        let ctx = coordinator.ctx.clone();
        let provider = coordinator.provider.clone();
        let id = child.clone();
        tokio::spawn(async move {
            use futures::FutureExt;
            let (_binding, _permit) = (binding, permit);
            let work = async {
                // Setup must be inside catch_unwind too. The assignment is
                // already durable, so a panic must finish this worker, not
                // strand it as active or cause the scheduler to replay it.
                let provider = provider.fork();
                let registry = serverless_registry(provider.clone()).await;
                let _endpoint = Endpoint {
                    room: room.clone(),
                    caller: id.clone(),
                    launch: None,
                }
                .install(&registry)
                .await;
                let mut session = Session::create_with_id(id.clone(), None, None);
                let mobile = remote_exec::sandbox::managed(&room.root);
                if mobile {
                    session.system_prompt = Some(super::sandbox::system_prompt(true));
                }
                session.use_external_store();
                // This is a fresh worker, not a saved model selection. The fork
                // already owns the route and rotation policy. Let Agent read
                // its model instead of re-selecting it from a bare display ID.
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
                if mobile {
                    agent.set_memory_enabled(false);
                }
                crate::tool::restrict_swarm_child(&room.root, &id)?;
                room.attach(&id, agent.soft_interrupt_queue())?;
                agent
                    .run_once_capture_observed(&input, None, Some(&live))
                    .await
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
            drop(_permit);
            if let Err(e) = room.finish(&id, status, report) {
                crate::logging::warn(&format!("gateway worker status persistence failed: {e}"));
            }
        });
        Ok(child)
    }
}
