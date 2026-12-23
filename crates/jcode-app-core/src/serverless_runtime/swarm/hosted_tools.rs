// Purpose: Install scoped swarm and todo tools with restricted schemas and serialized mutations.
// Invariants: Validate caller identity and roll back provisional todos when a launch fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/hosted_tools.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/hosted_tools.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// └── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
use super::*;

// Registry clones may outlive an agent. Only live turns and workers should
// pin the journal lease across a gateway upgrade.
struct HostedTool(Weak<Endpoint>, CommunicateTool, &'static [&'static str]);
pub(super) const SPAWN_INHERITANCE: &str = "Hosted workers inherit the current model and attached workspace. Omit model and working_dir when spawning.";

#[async_trait::async_trait]
impl Tool for HostedTool {
    fn name(&self) -> &str {
        "swarm"
    }
    fn description(&self) -> &str {
        "Gateway swarm. Root can spawn named todo lanes in the attached workspace, stop workers and await_members. All members can list, check status and send direct messages. Completion reports reach the running parent or its next turn."
    }
    fn parameters_schema(&self) -> Value {
        let mut schema = self.1.parameters_schema();
        let properties = &mut schema["properties"];
        if let Some(fields) = properties.as_object_mut() {
            fields.remove("working_dir");
            fields.remove("model");
        }
        properties["action"]["enum"] = serde_json::json!(self.2);
        if self.2.contains(&"await_members") {
            properties["session_ids"]["description"] = "await_members: omit to follow the whole room, including workers joining during the wait.".into();
            properties["target_status"]["items"]["enum"] =
                serde_json::json!(["running", "completed", "stopped", "failed"]);
            properties["target_status"]["description"] =
                "await_members: defaults to completed/stopped/failed.".into();
            properties["timeout_minutes"]["maximum"] = 60.into();
            properties["timeout_minutes"]["description"] =
                "await_members: 1-60 minutes. Hosted wait IDs track notices only.".into();
            for field in ["notify", "wake"] {
                properties[field]["description"] = "await_members: set both notify and wake false to suppress wait notices. Never starts an idle turn.".into();
            }
        } else if let Some(properties) = properties.as_object_mut() {
            for key in [
                "session_ids",
                "mode",
                "target_status",
                "timeout_minutes",
                "notify",
                "wake",
            ] {
                properties.remove(key);
            }
        }
        schema
    }
    async fn execute(&self, mut input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let endpoint = self.0.upgrade().context("swarm turn ended")?;
        ensure!(ctx.session_id == endpoint.caller, "swarm session mismatch");
        let action = input["action"].as_str().context("swarm action required")?;
        ensure!(self.2.contains(&action), "unsupported hosted swarm action");
        if action != "spawn" {
            if action == "await_members"
                && let Some(minutes) = input["timeout_minutes"].as_u64()
            {
                input["timeout_minutes"] = minutes.min(60).into();
            }
            return HOSTED.scope(endpoint, self.1.execute(input, ctx)).await;
        }
        // Old schemas and scripts can still send overrides. Reject them
        // before CommunicateTool writes a lane, even provisionally.
        ensure!(
            input["model"].is_null() && input["working_dir"].is_null(),
            SPAWN_INHERITANCE
        );
        // CommunicateTool seeds the requested lane before asking the gateway
        // to launch. A rejected launch must not leave a phantom lane or append
        // duplicate tasks to an existing one when the caller retries.
        let _guard = endpoint.room.spawn_lock.lock().await;
        endpoint.check(&ctx.session_id, true)?;
        let before = crate::todo::load_todos(&endpoint.caller)?;
        let result = HOSTED
            .scope(endpoint.clone(), self.1.execute(input, ctx))
            .await;
        if result.is_err() && crate::todo::load_todos(&endpoint.caller)? != before {
            crate::todo::save_todos(&endpoint.caller, &before)?;
        }
        result
    }
}
// Serialize read/modify/write and lane mirroring with both kinds of spawn.
// Otherwise simultaneous worker saves can each overwrite the other's lane.
struct HostedTodo(Weak<Endpoint>, Arc<dyn Tool>);
#[async_trait::async_trait]
impl Tool for HostedTodo {
    fn name(&self) -> &str {
        self.1.name()
    }
    fn description(&self) -> &str {
        self.1.description()
    }
    fn parameters_schema(&self) -> Value {
        let mut schema = self.1.parameters_schema();
        // Gateway room wait IDs are not process-backed or daemon-local tasks.
        let fields = &mut schema["properties"]["add"]["items"]["properties"];
        fields["waiting_on"]["description"] = "Pause on this session's background task IDs only. Hosted swarm wait IDs are not task IDs. null clears.".into();
        fields["requires_user_auth"]["description"] = "Pause only for user authentication you cannot complete. Approvals, decisions, retries and waits on other agents do not qualify. null clears.".into();
        schema
    }
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let endpoint = self.0.upgrade().context("todo turn ended")?;
        let _guard = endpoint.room.spawn_lock.lock().await;
        endpoint.check(&ctx.session_id, false)?;
        let result = self.1.execute(input, ctx).await?;
        endpoint.room.rescan.send_replace(());
        Ok(result)
    }
}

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
    pub(super) async fn install(self, registry: &Registry) -> Arc<Self> {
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
}
