// Purpose: Scope build, inspection, reload and offline screenshot commands to a detected Desktop checkout.
// Invariants: Require a working directory, constrain output paths and never send a reload during screenshot capture.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev/host.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev/process.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev_tests.rs
// ├── crates/jcode-selfdev-types/src/desktop.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: Jcode [runtime]
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// └── crates/jcode-app-core/src/tool/registry_builtins.rs
//! Desktop-only development commands. Never invokes CLI selfdev or manipulates focus.
use super::{Tool, ToolContext, ToolOutput};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

pub struct DesktopSelfDevTool;

impl DesktopSelfDevTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
struct Input {
    action: String,
    #[serde(default)]
    instance: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
    /// Fixture flags forwarded to scripts/screenshot.py, e.g. ["--accounts"].
    #[serde(default)]
    screenshot_args: Option<Vec<String>>,
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    auto_crop: Option<bool>,
    #[serde(default)]
    attach_to_release: Option<bool>,
}

#[async_trait]
impl Tool for DesktopSelfDevTool {
    fn name(&self) -> &str {
        "desktop_selfdev"
    }

    fn description(&self) -> &str {
        "Build, reload, test, or screenshot Jcode Desktop from its checkout (not the CLI)."
    }

    fn parameters_schema(&self) -> Value {
        json!({"type":"object", "required":["action"], "properties": {
            "intent": super::intent_schema_property(),
            "action": {"type":"string", "enum":["status","build","reload","reload-bridge","test","screenshot","before-after","inspect"], "description":"reload rebuilds/reloads Desktop. reload-bridge restarts the harness API bridge onto this checkout's newest build. Never restart the bridge by hand from bash: this session talks through it. For UI changes: screenshot a baseline before editing, then before-after composes a side-by-side diff PNG."},
            "instance": {"type":"string", "enum":INSTANCES, "description":"Required if several Desktops run. single-panel hosts all --single-panel windows."},
            "command": {"type":"string", "description":"Test command, run in the Desktop checkout. Default cargo test."},
            "output": {"type":"string", "description":"PNG path under target/. Defaults: desktop-selfdev.png or desktop-before-after.png; private Xvfb."},
            "screenshot_args": {"type":"array", "items":{"type":"string"}, "description":"Screenshot fixture flags, e.g. [\"--accounts\"]. Keep baseline and after flags identical."},
            "before": {"type":"string", "description":"before-after: baseline PNG path under target/ from an earlier screenshot."},
            "after": {"type":"string", "description":"before-after: after PNG under target/. Omit to capture a fresh offline screenshot now."},
            "title": {"type":"string", "description":"before-after: header title, also the release attachment name."},
            "auto_crop": {"type":"boolean", "description":"before-after: crop tightly around changed pixels."},
            "attach_to_release": {"type":"boolean", "description":"Save before-after in changelog/discord for release. Inspect with read before committing."},
            "timeout_seconds": {"type":"integer", "minimum":1, "maximum":600, "description":"Default 120. For longer jobs use bash."}
        }})
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        // No process-global cwd fallback: an absent context must not grant this mode.
        let root = desktop_root(ctx.working_dir.as_deref())?;
        let input: Input = serde_json::from_value(input)?;
        let timeout = input.timeout_seconds.unwrap_or(120);
        if !(1..=600).contains(&timeout) {
            bail!("timeout_seconds must be between 1 and 600");
        }
        if input.command.is_some() && input.action != "test" {
            bail!("command is supported only for test");
        }
        if input.output.is_some() && !matches!(input.action.as_str(), "screenshot" | "before-after")
        {
            bail!("output is supported only for screenshot and before-after");
        }
        if input.screenshot_args.is_some()
            && !matches!(input.action.as_str(), "screenshot" | "before-after")
        {
            bail!("screenshot_args is supported only for screenshot and before-after");
        }
        match input.action.as_str() {
            #[cfg(unix)]
            "reload-bridge" => {
                let launch = super::bridge_reload::desktop_bridge_launch(&root)?;
                return Ok(
                    super::bridge_reload::spawn_bridge_reload(&ctx.session_id, launch).await,
                );
            }
            "status" | "reload" | "build-reload" | "inspect" | "build" => (),
            "test" | "screenshot" => {
                let spec = command_spec(&root, &input, "debug", None)?;
                return run_command(&root, spec, timeout).await;
            }
            "before-after" | "before_after" => return before_after(&root, &input, timeout).await,
            other => bail!("Unknown desktop_selfdev action: {other}"),
        }
        let endpoint = select_instance(input.instance.as_deref())?;
        let mut host = match endpoint {
            Some(path) => Some(connect_host(&root, &path).await?),
            None => None,
        };
        if input.action == "status" {
            return Ok(ToolOutput::new(serde_json::to_string_pretty(&json!({
                "mode":"desktop", "repo":root,
                "instance": host.as_ref().map(|h| json!({"socket":h.path,"pid":h.pid,"profile":h.profile})),
                "default_build_profile":"debug", "reload_completion_verifiable":true,
                "note":"Instance metadata only. Host C protocol acknowledges reload completion (falls back to R on older hosts). Inspect lists UI preview states, not full app state."
            }))?));
        }
        // Desktop's C protocol rebuilds, reloads, and replies with completion status
        // (falling back to legacy R on older hosts). Keep build-reload callable for
        // older transcripts without advertising a duplicate action.
        if matches!(input.action.as_str(), "reload" | "build-reload") {
            let host = host.as_mut().context(
                "No Desktop instance is running. Start Desktop from this checkout first.",
            )?;
            let completed = host.reload(&root, timeout).await?;
            let message = if completed {
                "Host rebuilt and reloaded the Desktop UI cleanly."
            } else {
                "Host acknowledged legacy R (queued rebuild-and-reload). Restart the Desktop host once to enable completion acknowledgement."
            };
            return Ok(ToolOutput::new(serde_json::to_string_pretty(&json!({
                "action":input.action,"socket":host.path,"pid":host.pid,
                "acknowledged":true,"completed":completed,
                "message":message
            }))?));
        }
        let profile = host.as_ref().map(|h| h.profile.as_str()).unwrap_or("debug");
        let pid = host.as_ref().map(|h| h.pid);
        let spec = command_spec(&root, &input, profile, pid)?;
        // Release the read-only probe connection before running a potentially long job.
        drop(host);
        run_command(&root, spec, timeout).await
    }
}

fn desktop_root(cwd: Option<&Path>) -> Result<PathBuf> {
    cwd.and_then(jcode_selfdev_types::desktop_repo_root)
        .context("desktop_selfdev is available only inside a Jcode Desktop source checkout (ctx.working_dir). It is distinct from CLI selfdev.")
}

mod host;
use host::*;
mod process;
use process::*;

fn command_spec(
    root: &Path,
    input: &Input,
    profile: &str,
    pid: Option<u32>,
) -> Result<CommandSpec> {
    let (program, args, note) = match input.action.as_str() {
        "build" => {
            let mut args = vec!["build", "-p", "jcode-desktop", "-p", "jcode-desktop-ui"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>();
            if profile == "release" {
                args.push("--release".into());
            } else if profile != "debug" {
                args.extend(["--profile".into(), profile.into()]);
            }
            (
                "cargo",
                args,
                format!("Paired Desktop host/UI build, profile {profile}. Does not reload."),
            )
        }
        "test" => match &input.command {
            Some(command) if !command.trim().is_empty() => (
                "bash",
                vec!["-c".into(), command.clone()],
                "Provided test command, Desktop repository cwd.".into(),
            ),
            Some(_) => bail!("test command must not be empty"),
            None => (
                "cargo",
                vec!["test".into()],
                "Desktop repository tests.".into(),
            ),
        },
        "screenshot" => {
            let output = Path::new(input.output.as_deref().unwrap_or("desktop-selfdev.png"));
            if output.as_os_str().is_empty()
                || output
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                bail!("Screenshot output must be a relative path under target without . or ..");
            }
            let output = target_path(root, output)?;
            let mut args = vec!["scripts/screenshot.py".into(), output.display().to_string()];
            args.extend(screenshot_flags(input)?);
            ("python3", args, "Build current debug Desktop and capture a private Xvfb/offline fixture. Independent of the live host, not a capture of its window.".into())
        }
        "inspect" => {
            let pid = pid.context("No verified Desktop instance for inspection. Start Desktop with --hot-reload first.")?;
            ("python3", vec!["scripts/preview-state.py".into(), "--list".into(), "--pid".into(), pid.to_string()],
                "Read-only UI preview catalog. Requires the host's self-development preview endpoint. Not full live application state.".into())
        }
        _ => bail!("Action does not route to a subprocess"),
    };
    Ok(CommandSpec {
        program: program.into(),
        args,
        note,
    })
}

/// Resolve a relative path under the Desktop checkout's target/, refusing escapes and symlinks.
fn target_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        bail!(
            "Path must be relative under target without . or ..: {}",
            relative.display()
        );
    }
    let path = root.join("target").join(relative);
    // Refuse existing symlink components, including target, before anything writes.
    reject_symlink_components(&path)?;
    Ok(path)
}

fn screenshot_flags(input: &Input) -> Result<Vec<String>> {
    let flags = input.screenshot_args.as_deref().unwrap_or(&[]).to_vec();
    for flag in &flags {
        let name = flag.split('=').next().unwrap_or("");
        if !name.starts_with("--")
            || name.len() < 3
            || !name[2..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
            || name == "--binary"
        {
            bail!(
                "Invalid screenshot flag {flag:?}. Use scripts/screenshot.py fixture flags like --accounts."
            );
        }
    }
    Ok(flags)
}

fn release_slug(title: &str) -> String {
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug: String = slug.chars().take(60).collect();
    if slug.is_empty() {
        "ui-change".into()
    } else {
        slug
    }
}

/// Desktop analogue of CLI `selfdev before-after`: compose a baseline and a
/// fresh offline screenshot into one side-by-side diff PNG.
async fn before_after(root: &Path, input: &Input, timeout: u64) -> Result<ToolOutput> {
    let before = input
        .before
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .context(
            "`before` is required: capture a baseline first with action=screenshot before editing",
        )?;
    let before = target_path(root, Path::new(before.trim()))?;
    if !before.is_file() {
        bail!("`before` file not found: {}", before.display());
    }
    let mut capture = None;
    let after = match input.after.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(after) => target_path(root, Path::new(after.trim()))?,
        None => {
            let after = target_path(root, Path::new("desktop-selfdev-after.png"))?;
            let mut args = vec!["scripts/screenshot.py".into(), after.display().to_string()];
            args.extend(screenshot_flags(input)?);
            let spec = CommandSpec {
                program: "python3".into(),
                args,
                note: "Capture the after state on a private Xvfb with offline fixtures.".into(),
            };
            let (ok, report) = run_command_status(root, spec, timeout).await?;
            if !ok {
                return Ok(ToolOutput::new(report));
            }
            capture = Some(report);
            after
        }
    };
    if !after.is_file() {
        bail!("`after` file not found: {}", after.display());
    }
    let attach = input.attach_to_release.unwrap_or(false);
    let output = if attach {
        if input.output.is_some() {
            bail!("output and attach_to_release are mutually exclusive");
        }
        let dir = root.join("changelog").join("discord");
        reject_symlink_components(&dir)?;
        std::fs::create_dir_all(&dir)?;
        let slug = release_slug(input.title.as_deref().unwrap_or("ui-change"));
        dir.join(format!("desktop-{slug}.png"))
    } else {
        target_path(
            root,
            Path::new(
                input
                    .output
                    .as_deref()
                    .unwrap_or("desktop-before-after.png"),
            ),
        )?
    };
    let mut args = vec![
        "scripts/compose_before_after.py".into(),
        "--before".into(),
        before.display().to_string(),
        "--after".into(),
        after.display().to_string(),
        "--output".into(),
        output.display().to_string(),
    ];
    if let Some(title) = input.title.as_deref().filter(|s| !s.trim().is_empty()) {
        args.extend(["--title".into(), title.trim().into()]);
    }
    if input.auto_crop == Some(true) {
        args.push("--auto-crop".into());
    }
    let spec = CommandSpec {
        program: "python3".into(),
        args,
        note: "Compose a side-by-side before/after diff PNG.".into(),
    };
    let (ok, report) = run_command_status(root, spec, timeout).await?;
    if !ok {
        return Ok(ToolOutput::new(report));
    }
    let release_note = if attach {
        " Saved under changelog/discord/: commit and push it after checking, and the next Desktop release announcement attaches it."
    } else {
        ""
    };
    Ok(ToolOutput::new(serde_json::to_string_pretty(&json!({
        "png": output,
        "before": before,
        "after": after,
        "after_capture": capture,
        "compose": report,
        "next": format!("Call read on {} and verify the diff renders cleanly and shows no private data.{release_note}", output.display()),
    }))?))
}

#[cfg(test)]
#[path = "desktop_selfdev_tests.rs"]
mod tests;
