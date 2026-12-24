// Purpose: Read a justrust watch stream and format the most relevant build for this session.
// Invariants: Prefer session matches over repository matches, expire completions and tolerate a missing executable.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/justrust_status/tests.rs
// ├── external: anyhow [runtime]
// ├── external: justrust [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/justrust_status/tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
//! Nonblocking consumer of justrust's public `status --json` interface.
//! This is UI-only telemetry: missing justrust or a failed query never affects
//! a tool invocation, and an SSH client must not show the laptop's builds.

use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt as _;

const RETRY_INTERVAL: Duration = Duration::from_secs(10);
const FIRST_LINE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE: usize = 512 * 1024;
const COMPLETION_RETENTION: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Snapshot {
    #[serde(default)]
    active: Vec<Active>,
    recent: Option<Finished>,
}

#[derive(Debug, Default, Deserialize)]
struct Active {
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    place: String,
    #[serde(default)]
    elapsed: f64,
    agent_session: Option<String>,
    #[serde(default)]
    ncpu: usize,
    cpu_cores: Option<f64>,
    #[serde(default)]
    live: Live,
    estimate: Option<Estimate>,
}

#[derive(Debug, Default, Deserialize)]
struct Live {
    #[serde(default)]
    phase: String,
    #[serde(default)]
    done: usize,
    #[serde(default)]
    total: usize,
    #[serde(default)]
    active: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Estimate {
    remaining: f64,
}

#[derive(Debug, Clone, Deserialize)]
struct Finished {
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    place: String,
    wall: f64,
    ok: bool,
    ago: f64,
    agent_session: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Active,
    Success,
    Failure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRow {
    pub text: String,
    pub tone: Tone,
    pub own_session: bool,
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}

fn duration(seconds: f64) -> String {
    let seconds = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    if seconds < 60.0 {
        format!("{seconds:.0}s")
    } else if seconds < 3600.0 {
        format!("{}m{:02}s", seconds as u64 / 60, seconds as u64 % 60)
    } else {
        format!("{}h{:02}m", seconds as u64 / 3600, seconds as u64 / 60 % 60)
    }
}

fn location(place: &str) -> &'static str {
    match place {
        "hosted" => "remote/hosted",
        "remote" => "remote",
        "local" => "local",
        _ => "location unknown",
    }
}

fn context(cwd: &str, args: &[String], label: &str) -> String {
    let repo = Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let operation = args.iter().find(|arg| {
        matches!(
            arg.as_str(),
            "build" | "b" | "check" | "c" | "test" | "t" | "clippy" | "run" | "r" | "bench" | "doc"
        )
    });
    match operation {
        Some(operation) => format!("{} {}", clean(operation), clean(repo)),
        None => clean(label),
    }
}

fn relevance(
    run_session: Option<&str>,
    cwd: &str,
    session: Option<&str>,
    repo: Option<&str>,
) -> u8 {
    if session.is_some() && run_session == session {
        2
    } else if repo
        .is_some_and(|repo| !repo.is_empty() && !cwd.is_empty() && Path::new(cwd).starts_with(repo))
    {
        1
    } else {
        0
    }
}

impl Snapshot {
    fn row(&self, session: Option<&str>, repo: Option<&str>, age: Duration) -> Option<StatusRow> {
        let matching = self
            .active
            .iter()
            .filter(|run| relevance(run.agent_session.as_deref(), &run.cwd, session, repo) > 0);
        let matching_count = matching.clone().count();
        let active = matching
            .max_by_key(|run| relevance(run.agent_session.as_deref(), &run.cwd, session, repo));
        if let Some(run) = active {
            let mut text = format!(
                "justrust [{}] {} · {}",
                location(&run.place),
                context(&run.cwd, &run.args, &run.label),
                duration(run.elapsed + age.as_secs_f64())
            );
            match run
                .cpu_cores
                .filter(|cores| cores.is_finite() && *cores >= 0.0)
            {
                Some(cores) if run.ncpu > 0 => {
                    text.push_str(&format!(" · {cores:.1}/{} cores", run.ncpu))
                }
                Some(cores) => text.push_str(&format!(" · {cores:.1} cores")),
                None if run.ncpu > 0 => text.push_str(&format!(" · ?/{} cores", run.ncpu)),
                None => {}
            }
            let phase = clean(&run.live.phase);
            if !phase.is_empty() {
                text.push_str(&format!(" · {phase}"));
            }
            if run.live.total > 0 {
                text.push_str(&format!(" {}/{}", run.live.done, run.live.total));
            }
            if let Some(unit) = run.live.active.first() {
                text.push_str(&format!(" · {}", clean(unit)));
            }
            if let Some(estimate) = &run.estimate
                && estimate.remaining.is_finite()
                && estimate.remaining > 0.0
            {
                text.push_str(&format!(
                    " · ~{} left",
                    duration((estimate.remaining - age.as_secs_f64()).max(0.0))
                ));
            }
            if matching_count > 1 {
                let others = matching_count - 1;
                let noun = if others == 1 { "build" } else { "builds" };
                text.push_str(&format!(" · +{others} other active {noun}"));
            }
            return Some(StatusRow {
                text,
                tone: Tone::Active,
                own_session: relevance(run.agent_session.as_deref(), &run.cwd, session, repo) == 2,
            });
        }
        let run = self.recent.as_ref()?;
        if !run.ago.is_finite()
            || run.ago < 0.0
            || run.ago + age.as_secs_f64() > COMPLETION_RETENTION.as_secs_f64()
        {
            return None;
        }
        // Scope is required even with older producers: unknown ownership must
        // not expose another session's completion.
        if relevance(run.agent_session.as_deref(), &run.cwd, session, repo) == 0 {
            return None;
        }
        Some(StatusRow {
            text: format!(
                "justrust [{}] {} · {} in {}",
                location(&run.place),
                context(&run.cwd, &run.args, &run.label),
                if run.ok { "finished" } else { "failed" },
                duration(run.wall)
            ),
            tone: if run.ok { Tone::Success } else { Tone::Failure },
            own_session: relevance(run.agent_session.as_deref(), &run.cwd, session, repo) == 2,
        })
    }
}

/// One long-lived `justrust status --json --watch` per client. justrust
/// prints a line only when the status changes and sleeps on inotify while no
/// build runs, so an idle client costs nothing (a one-shot query per second
/// used to spawn a process every second in every window).
fn spawn_stream(
    program: std::ffi::OsString,
) -> tokio::sync::watch::Receiver<Option<Option<Arc<Snapshot>>>> {
    let (sender, receiver) = tokio::sync::watch::channel(None);
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async move {
            if let Err(error) = stream(&program, &sender).await {
                crate::logging::debug(&format!("Build status stream ended: {error:#}"));
            }
            // Some(None) tells the poller the stream is gone.
            if sender.send(Some(None)).is_err() {
                crate::logging::debug("Build status receiver closed");
            }
        });
    }
    receiver
}

async fn stream(
    program: &std::ffi::OsStr,
    sender: &tokio::sync::watch::Sender<Option<Option<Arc<Snapshot>>>>,
) -> anyhow::Result<()> {
    use anyhow::Context;
    use tokio::io::AsyncBufReadExt;
    let mut child = jcode_env::tokio_command(program)
        .args(["status", "--json", "--watch", "1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("start justrust status stream")?;
    let stdout = child.stdout.take().context("stdout was not piped")?;
    let mut reader = tokio::io::BufReader::new(stdout);
    let mut line = Vec::new();
    let mut first = true;
    loop {
        line.clear();
        let limit = if first {
            FIRST_LINE_TIMEOUT
        } else {
            Duration::from_secs(365 * 24 * 3600)
        };
        let mut limited = (&mut reader).take((MAX_RESPONSE + 1) as u64);
        let next = limited.read_until(b'\n', &mut line);
        let read = tokio::select! {
            read = tokio::time::timeout(limit, next) => {
                read.context("first status line timed out")?
            }
            () = sender.closed() => return Ok(()),
        };
        first = false;
        let n = read.context("read justrust status stream")?;
        anyhow::ensure!(n > 0, "justrust status stream closed");
        anyhow::ensure!(
            line.ends_with(b"\n") || n <= MAX_RESPONSE,
            "justrust status line exceeds {MAX_RESPONSE} bytes"
        );
        let snapshot: Snapshot =
            serde_json::from_slice(&line).context("decode justrust status line")?;
        if sender.send(Some(Some(Arc::new(snapshot)))).is_err() {
            return Ok(());
        }
    }
}

#[derive(Default)]
pub(crate) struct Poller {
    stream: Option<tokio::sync::watch::Receiver<Option<Option<Arc<Snapshot>>>>>,
    snapshot: Option<Arc<Snapshot>>,
    received: Option<Instant>,
    next_start: Option<Instant>,
    row: Option<StatusRow>,
    last_finished: Option<(Finished, Instant)>,
}

impl Poller {
    pub(crate) fn row(&self) -> Option<&StatusRow> {
        self.row.as_ref()
    }

    /// Never waits on the subprocess or the filesystem on the UI thread.
    pub(crate) fn refresh(
        &mut self,
        session: Option<&str>,
        repo: Option<&str>,
        enabled: bool,
    ) -> bool {
        let previous = self.row.clone();
        if !enabled {
            self.row = None;
            self.snapshot = None;
            self.last_finished = None;
            self.stream = None;
            return self.row != previous;
        }
        let now = Instant::now();
        let mut ended = false;
        if let Some(receiver) = &mut self.stream
            && receiver.has_changed().unwrap_or(true)
        {
            match receiver.borrow_and_update().clone() {
                Some(Some(snapshot)) => {
                    if let Some(run) = snapshot.recent.as_ref()
                        && relevance(run.agent_session.as_deref(), &run.cwd, session, repo) > 0
                    {
                        self.last_finished = Some((run.clone(), now));
                    }
                    self.snapshot = Some(snapshot);
                    self.received = Some(now);
                }
                Some(None) => ended = true,
                None => {}
            }
        }
        if ended {
            self.stream = None;
            self.snapshot = None;
            self.next_start = Some(now + RETRY_INTERVAL);
        }
        // A live stream's snapshot stays current until the next line: an
        // active build prints every second, an idle one never needs to.
        self.row = self.snapshot.as_ref().and_then(|snapshot| {
            let age = self
                .received
                .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
            let fresh = !snapshot.active.is_empty() && age < Duration::from_secs(5)
                || snapshot.active.is_empty();
            fresh.then(|| snapshot.row(session, repo, age)).flatten()
        });
        if self.row.is_none()
            && let Some((run, received)) = &self.last_finished
        {
            self.row = Snapshot {
                active: Vec::new(),
                recent: Some(run.clone()),
            }
            .row(session, repo, now.saturating_duration_since(*received));
        }
        if self.stream.is_none()
            && self.next_start.is_none_or(|next| now >= next)
            && tokio::runtime::Handle::try_current().is_ok()
        {
            self.stream = Some(spawn_stream("justrust".into()));
            self.next_start = Some(now + RETRY_INTERVAL);
        }
        self.row != previous
    }
}

#[cfg(test)]
mod tests;
