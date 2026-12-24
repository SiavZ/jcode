// Purpose: Start and stop child processes, with a pseudo-terminal on Unix, and read process CPU time.
// Invariants: Pseudo-terminal and file time helpers exist only on Unix. CPU time is zero elsewhere.
// Outbound module/file tree:
// tests/e2e/test_support/child_process.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: std [test]
// └── tests/e2e/test_support/mod.rs
use super::*;

pub(crate) fn kill_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
pub(crate) struct PtyChild {
    pub(crate) child: Child,
    input: std::fs::File,
    output: Arc<Mutex<Vec<u8>>>,
}

#[cfg(unix)]
impl PtyChild {
    pub(crate) fn send_input(&mut self, input: &str) -> Result<()> {
        use std::io::Write;

        self.input.write_all(input.as_bytes())?;
        self.input.flush()?;
        Ok(())
    }

    pub(crate) fn send_command(&mut self, command: &str) -> Result<()> {
        self.send_input(command)?;
        self.send_input("\r")
    }

    pub(crate) fn output_text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }
}

#[cfg(unix)]
pub(crate) fn spawn_pty_child(mut cmd: Command) -> Result<PtyChild> {
    let (master, slave) = jcode_sys::openpty(40, 120)?;
    let master = std::fs::File::from(master);
    let slave = std::fs::File::from(slave);
    let writer = master.try_clone()?;

    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.stdin(Stdio::from(slave.try_clone()?));
    cmd.stdout(Stdio::from(slave.try_clone()?));
    cmd.stderr(Stdio::from(slave));

    let child = cmd.spawn()?;
    let output = Arc::new(Mutex::new(Vec::new()));
    let output_clone = Arc::clone(&output);
    std::thread::spawn(move || {
        let mut master = master;
        let mut buf = [0u8; 4096];
        loop {
            match master.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => output_clone.lock().unwrap().extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
    });

    Ok(PtyChild {
        child,
        input: writer,
        output,
    })
}

#[cfg(unix)]
pub(crate) fn set_file_mtime(path: &std::path::Path, when: std::time::SystemTime) -> Result<()> {
    when.duration_since(std::time::UNIX_EPOCH)
        .context("mtime must be after unix epoch")?;
    std::fs::File::options().write(true).open(path)?.set_times(
        std::fs::FileTimes::new()
            .set_accessed(when)
            .set_modified(when),
    )?;
    Ok(())
}

#[cfg(unix)]
pub(crate) fn current_process_cpu_time() -> Result<Duration> {
    Ok(jcode_sys::process_cpu_time()?)
}

#[cfg(not(unix))]
pub(crate) fn current_process_cpu_time() -> Result<Duration> {
    Ok(Duration::ZERO)
}
