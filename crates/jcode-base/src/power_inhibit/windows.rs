// Purpose: Maintain the execution-state request on a dedicated Windows thread.
// Invariants: Report acquisition before returning the guard and clear the request on the owning thread before join.
// Outbound module/file tree:
// crates/jcode-base/src/power_inhibit/windows.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: std [runtime]
// └── external: windows_sys [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/power_inhibit/windows.rs
// ├── crates/jcode-base/src/power_inhibit.rs
// └── crates/jcode-base/src/power_inhibit/tests.rs
use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
pub(super) struct WindowsPowerGuard {
    stop_tx: Option<Sender<()>>,
    done_rx: Option<Receiver<io::Result<()>>>,
    thread: Option<JoinHandle<()>>,
}

impl WindowsPowerGuard {
    pub(super) fn acquire() -> io::Result<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("jcode-power-inhibit".to_string())
            .spawn(move || run_windows_power_guard(ready_tx, stop_rx, done_tx))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_tx: Some(stop_tx),
                done_rx: Some(done_rx),
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                if thread.join().is_err() {
                    return Err(io::Error::other("Windows power guard thread panicked"));
                }
                Err(error)
            }
            Err(error) => {
                if thread.join().is_err() {
                    return Err(io::Error::other("Windows power guard thread panicked"));
                }
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!("Windows power guard exited before acquisition: {error}"),
                ))
            }
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    pub(super) fn stop(&mut self) -> io::Result<()> {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _stop_signal_sent = stop_tx.send(()).is_ok();
        }

        let clear_result = match self.done_rx.take() {
            Some(done_rx) => done_rx.recv().map_err(|error| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!("Windows power guard exited before cleanup: {error}"),
                )
            })?,
            None => Ok(()),
        };

        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            return Err(io::Error::other("Windows power guard thread panicked"));
        }

        clear_result
    }
}

impl Drop for WindowsPowerGuard {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            jcode_logging::warn(&format!("failed to stop Windows power guard: {error}"));
        }
    }
}

fn run_windows_power_guard(
    ready_tx: mpsc::SyncSender<io::Result<()>>,
    stop_rx: Receiver<()>,
    done_tx: mpsc::SyncSender<io::Result<()>>,
) {
    use jcode_sys::windows::set_thread_execution_state;

    if let Err(error) = set_thread_execution_state(windows_execution_state_flags()) {
        drop(ready_tx.send(Err(error)));
        return;
    }

    if ready_tx.send(Ok(())).is_err() {
        if set_thread_execution_state(windows_clear_execution_state_flags()).is_err() {
            jcode_logging::warn("failed to clear Windows power guard after receiver disconnect");
        }
        return;
    }

    let _stop_requested = stop_rx.recv().is_ok();
    let result = set_thread_execution_state(windows_clear_execution_state_flags()).map(|_| ());
    drop(done_tx.send(result));
}

pub(super) fn windows_execution_state_flags() -> u32 {
    use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED};

    ES_CONTINUOUS | ES_SYSTEM_REQUIRED
}

fn windows_clear_execution_state_flags() -> u32 {
    windows_sys::Win32::System::Power::ES_CONTINUOUS
}
