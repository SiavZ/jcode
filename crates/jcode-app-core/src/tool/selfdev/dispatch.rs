// Purpose: Implement the selfdev tool and route each action to its handler, gating build-reload, logs, screenshots and bridge reload to self-dev sessions.
// Invariants: Self-dev-only actions in other sessions return guidance instead of running, and reload outside self-dev upgrades in place to a newer build.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/launch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/logs.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/tool/selfdev/setup.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/ui_diff.rs
// ├── external: async_trait [runtime]
// └── external: serde_json [runtime]
use super::*;

#[async_trait]
impl Tool for SelfDevTool {
    fn name(&self) -> &str {
        "selfdev"
    }

    fn description(&self) -> &str {
        // Default to the non-self-dev (on-ramp) description. The agent's tool
        // definition builder substitutes the self-dev description for canary
        // sessions via `SelfDevTool::description_for`.
        SelfDevTool::description_for(false)
    }

    fn parameters_schema(&self) -> Value {
        // Default to the non-self-dev (on-ramp) schema. The agent's tool
        // definition builder substitutes the full self-dev schema for canary
        // sessions via `SelfDevTool::schema_for`.
        SelfDevTool::schema_for(false)
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let params: SelfDevInput = serde_json::from_value(input)?;
        let action = params.action.clone();

        let title = format!("selfdev {}", action);
        let is_selfdev = SelfDevTool::session_is_selfdev(&ctx.session_id);

        let result = match action.as_str() {
            // Available in every session.
            "enter" => self.do_enter(params.prompt, &ctx).await,
            "setup" => self.do_setup(&ctx).await,
            "logs" if is_selfdev => {
                logs::output(SelfDevTool::resolve_repo_dir(ctx.working_dir.as_deref())).await
            }
            "logs" => Ok(ToolOutput::new(SelfDevTool::selfdev_only_action_message(
                "logs",
            ))),
            "status" => self.do_status().await,
            "find-config" => self.do_find_config(&ctx).await,
            "reload" => {
                if is_selfdev {
                    self.do_reload(
                        params.context,
                        &ctx.session_id,
                        ctx.execution_mode,
                        ctx.working_dir.as_deref(),
                        None,
                    )
                    .await
                } else {
                    self.do_reload_to_newer_build(&ctx).await
                }
            }

            // Self-dev-only actions: building, testing, and low-level socket
            // access only make sense once you are working on jcode itself.
            "build" => {
                self.do_build(
                    params.reason,
                    params.release_notes,
                    params.target,
                    params.notify,
                    params.wake,
                    &ctx,
                )
                .await
            }
            "build-reload" | "build_reload" => {
                if is_selfdev {
                    self.do_build_reload(
                        params.reason,
                        params.release_notes,
                        params.target,
                        params.context,
                        &ctx,
                    )
                    .await
                } else {
                    Ok(ToolOutput::new(SelfDevTool::selfdev_only_action_message(
                        "build-reload",
                    )))
                }
            }
            "cancel-build" => {
                self.do_cancel_build(params.request_id, params.task_id, &ctx)
                    .await
            }
            "reload-bridge" | "reload_bridge" => {
                if !is_selfdev {
                    Ok(ToolOutput::new(SelfDevTool::selfdev_only_action_message(
                        "reload-bridge",
                    )))
                } else {
                    #[cfg(unix)]
                    {
                        match crate::tool::bridge_reload::cli_bridge_launch() {
                            Ok(launch) => Ok(crate::tool::bridge_reload::spawn_bridge_reload(
                                &ctx.session_id,
                                launch,
                            )
                            .await),
                            Err(error) => Err(error),
                        }
                    }
                    #[cfg(not(unix))]
                    {
                        Ok(ToolOutput::new(
                            "reload-bridge is only supported on Unix platforms.",
                        ))
                    }
                }
            }
            "screenshot" => {
                if is_selfdev {
                    ui_diff::do_screenshot(
                        ui_diff::ScreenshotArgs {
                            size: params.size,
                            label: params.label,
                            crop_rows: params.crop_rows,
                            output: params.output,
                            sanitize: params.sanitize,
                            synthetic: params.synthetic,
                        },
                        SelfDevTool::resolve_repo_dir(ctx.working_dir.as_deref()),
                        &ctx,
                    )
                    .await
                } else {
                    Ok(ToolOutput::new(SelfDevTool::selfdev_only_action_message(
                        "screenshot",
                    )))
                }
            }
            "before-after" | "before_after" => {
                if is_selfdev {
                    ui_diff::do_before_after(
                        ui_diff::BeforeAfterArgs {
                            before: params.before,
                            after: params.after,
                            size: params.size,
                            label: params.label,
                            before_crop_rows: params.before_crop_rows,
                            after_crop_rows: params.after_crop_rows,
                            before_label: params.before_label,
                            after_label: params.after_label,
                            title: params.title,
                            output: params.output,
                            highlight_diff: params.highlight_diff,
                            auto_crop: params.auto_crop,
                            sanitize: params.sanitize,
                            synthetic: params.synthetic,
                            attach_to_discord: params.attach_to_discord,
                        },
                        SelfDevTool::resolve_repo_dir(ctx.working_dir.as_deref()),
                        &ctx,
                    )
                    .await
                } else {
                    Ok(ToolOutput::new(SelfDevTool::selfdev_only_action_message(
                        "before-after",
                    )))
                }
            }
            _ => Ok(ToolOutput::new(format!(
                "Unknown action: {}. In a self-dev session use 'build-reload', 'build', 'reload', \
                 'cancel-build', 'reload-bridge', 'status', 'screenshot', 'before-after', or 'logs'. \
                 Outside self-dev mode use 'enter', 'setup', 'reload', 'status', or 'find-config'.",
                action
            ))),
        };

        result.map(|output| output.with_title(title))
    }
}
