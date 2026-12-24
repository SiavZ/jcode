# Purpose: Start and stop the isolated jcode daemon of one benchmark trial.
# Invariants: A daemon that does not become ready is stopped.
# Outbound module/file tree:
# scripts/browser_handoff_benchmark_daemon.py
# ├── external: jcode [runtime]
# ├── external: os [runtime]
# ├── external: signal [runtime]
# ├── external: subprocess [runtime]
# └── external: time [runtime]
"""Start and stop the isolated jcode daemon for one benchmark trial."""

from __future__ import annotations

import os
import signal
import subprocess
import time


def terminate(process):
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def environment(runtime, mode="normal"):
    env = dict(os.environ)
    # Retain normal credentials/config, but do not inherit another agent's routing.
    for key in ('JCODE_SOCKET', 'JCODE_SESSION_ID', 'JCODE_PARENT_SESSION_ID'):
        env.pop(key, None)
    env['JCODE_RUNTIME_DIR'] = str(runtime)
    env['JCODE_BROWSER_HANDOFF_DISABLED'] = '1' if mode == 'direct' else '0'
    # Readiness uses server:info, which is gated even in an isolated home.
    env['JCODE_DEBUG_CONTROL'] = '1'
    return env


def start_server(binary, socket, env, log):
    process = subprocess.Popen([binary, '--no-update', '--no-selfdev', '--socket', str(socket),
                                'serve', '--server-name', 'browser-handoff-benchmark'],
                               stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
    try:
        deadline = time.monotonic() + 30
        last_probe = 'No readiness probe completed'
        while time.monotonic() < deadline and process.poll() is None:
            try:
                probe = subprocess.run([binary, '--no-update', '--no-selfdev',
                                        'debug', '--socket', str(socket), 'server:info'], env=env, capture_output=True, timeout=2)
                last_probe = (probe.stderr or probe.stdout).decode(errors='replace')[-2000:]
                if probe.returncode == 0:
                    return process
            except subprocess.TimeoutExpired:
                last_probe = 'Readiness probe timed out'
            time.sleep(.2)
        raise RuntimeError(f'Isolated daemon did not become ready. Inspect {log.name}. '
                           f'Last readiness response: {last_probe}')
    except BaseException:
        terminate(process)
        raise
