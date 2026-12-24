# Purpose: Drive the real jcode client in a pseudo-terminal.
# Invariants: Only login, cancel and quit commands may be typed. Raw output is never printed.
# Outbound module/file tree:
# tests/native_ssh_login/login_pty.py
# ├── external: contextlib [test]
# ├── external: errno [test]
# ├── external: fcntl [test]
# ├── external: os [test]
# ├── external: pty [test]
# ├── external: re [test]
# ├── external: selectors [test]
# ├── external: signal [test]
# ├── external: struct [test]
# ├── external: subprocess [test]
# ├── external: tempfile [test]
# ├── external: termios [test]
# ├── external: time [test]
# ├── external: urllib [test]
# ├── tests/native_ssh_login/remote.py
# └── tests/test_native_ssh_cli.py
"""PTY driver for the real CLI during login acceptance."""

import contextlib
import errno
import fcntl
import os
import pty
import re
import selectors
import signal
import struct
import subprocess
import tempfile
import termios
import time
from urllib.parse import parse_qs, urlsplit

from native_ssh_login.remote import INVALID_CODE_PREFIX, TIMEOUT, private_url_match, require
import test_native_ssh_cli as native


class LoginPTY:
    """Real CLI in a real PTY. No application-event injection or model messages."""

    def __init__(self, config, env, cwd, session_id):
        self.config = config
        self.socket_temp = tempfile.TemporaryDirectory(prefix="jlogin-", dir="/tmp")
        self.output = bytearray()
        self.ssh_children, self.sockets, self.answered = set(), set(), set()
        self.master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 60, 600, 0, 0))
        try:
            self.process = subprocess.Popen(native.local_command(config, tail=("--resume", session_id)),
                                            stdin=slave, stdout=slave, stderr=slave,
                                            env=dict(env, TMPDIR=self.socket_temp.name), cwd=cwd,
                                            preexec_fn=native.child_terminal, close_fds=True)
        finally:
            os.close(slave)
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.master, selectors.EVENT_READ)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=7)
            except subprocess.TimeoutExpired:
                os.killpg(self.process.pid, signal.SIGKILL)
                self.process.wait(timeout=5)
        for pid, started in self.ssh_children:
            info = native.process_info(pid)
            if info and info[1] == started:
                with contextlib.suppress(ProcessLookupError):
                    os.kill(pid, signal.SIGKILL)
        self.selector.close()
        os.close(self.master)
        self.socket_temp.cleanup()

    def pump(self, duration=0.15):
        deadline = time.monotonic() + duration
        while time.monotonic() < deadline:
            self.ssh_children.update(native.owned_ssh(self.process.pid))
            self.sockets.update(native.owned_sockets(self.socket_temp.name))
            for _, _ in self.selector.select(min(0.1, max(0, deadline - time.monotonic()))):
                try:
                    chunk = os.read(self.master, 65536)
                except OSError as error:
                    if error.errno == errno.EIO:
                        return
                    raise
                if not chunk:
                    return
                self.output.extend(chunk)
                require(len(self.output) <= 32 * 1024 * 1024, "Unbounded login PTY output")
                for query, reply in [(b"\x1b[6n", b"\x1b[1;1R"), (b"\x1b[?u", b"\x1b[?0u"),
                                     (b"\x1b[c", b"\x1b[?1;2c"), (b"\x1b[>c", b"\x1b[>0;0;0c")]:
                    for match in re.finditer(re.escape(query), self.output):
                        token = (query, match.start())
                        if token not in self.answered:
                            os.write(self.master, reply)
                            self.answered.add(token)

    def wait(self, marker, since=0, timeout=TIMEOUT):
        deadline = time.monotonic() + timeout
        next_repaint = time.monotonic() + 1
        while time.monotonic() < deadline:
            self.pump()
            text = native.visible(self.output[since:])
            if marker in text:
                return text
            require(self.process.poll() is None, "Login PTY exited before expected marker; raw output withheld")
            if time.monotonic() >= next_repaint:
                # The asynchronous action may finish after the first resize.
                # Request another complete terminal frame rather than treating
                # missing unchanged ANSI cells as a missing UI acknowledgement.
                self.repaint()
                next_repaint = time.monotonic() + 1
        raise AssertionError("Login PTY timed out waiting for " + marker.split("https://")[0] + "; raw output withheld")

    def command(self, command):
        require(command in {"/login", "/login openai", "/login claude", "/login openai-api", "/login not-a-provider", "/cancel", "/quit"},
                "Harness permits only non-inference login/quit commands")
        self.pump(0.2)
        mark = len(self.output)
        os.write(self.master, command.encode() + b"\r")
        return mark

    def repaint(self):
        """Request a real full frame before asserting labels after navigation.

        ANSI stripping is not terminal emulation: differential draws can omit
        unchanged cells and split visible labels in the captured byte stream.
        A kernel-delivered resize redraws the actual TUI without injecting any
        application state or exposing private terminal output.
        """
        for width in (599, 600):
            fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", 60, width, 0, 0))
            self.pump(0.3)

    def choose_startup_import(self, accept=False):
        """Respond only to the real empty-host offer, never to credential consent."""
        host = self.config["HOST"]
        self.wait(f"No logins are configured on {host}. Import a local login first?")
        self.pump(0.2)
        mark = len(self.output)
        # Enter alone exercises default No. Yes opens a chooser, not a transfer.
        os.write(self.master, b"yes\r" if accept else b"\r")
        self.repaint()
        self.wait(f"Login on {host}:", mark)
        if accept:
            self.wait("Import local OpenAI login", mark)
            self.wait("Import local Claude login", mark)
        else:
            self.wait("Anthropic/Claude", mark)
        return mark

    def dismiss_startup_import(self):
        self.choose_startup_import(False)
        mark = self.command("/cancel")
        self.wait("No authorization was started.", mark)

    def check_catalog_choices(self):
        # The full catalog exceeds the viewport. Filter rather than depending on
        # fixed row positions or expecting offscreen providers in terminal output.
        for query, labels in (
            ("openai api", ("OpenAI API", "API key")),
            ("copilot", ("GitHub Copilot", "device code")),
            ("import local", ("Import local OpenAI login", "Import local Claude login")),
        ):
            mark = len(self.output)
            os.write(self.master, b"\x1b[200~" + query.encode() + b"\x1b[201~")
            self.pump(0.3)
            self.repaint()
            for label in labels:
                self.wait(label, mark)
            os.write(self.master, b"\x1b")  # Clear nonempty filter, keep picker open.
            self.pump(0.2)

    def private_url(self, call, since=0):
        deadline = time.monotonic() + TIMEOUT
        while time.monotonic() < deadline:
            self.pump()
            url = private_url_match(native.visible(self.output[since:]), call)
            if url:
                return url
            require(self.process.poll() is None, "Login PTY exited before private authorization URL")
        raise AssertionError("Login PTY did not display the hash-matched private URL; output withheld")

    def callback(self, value, pending):
        parsed = urlsplit(value)
        query = parse_qs(parsed.query)
        require(parsed.hostname == "localhost" and query.get("state") != [pending["state"]]
                and query.get("code", [""])[0].startswith(INVALID_CODE_PREFIX),
                "Only intentionally invalid synthetic callback input is permitted")
        self.pump(0.2)
        mark = len(self.output)
        # Bracketed paste exercises the actual terminal's sensitive-input route.
        os.write(self.master, b"\x1b[200~" + value.encode() + b"\x1b[201~\r")
        return mark

    def quit(self):
        self.command("/quit")
        deadline = time.monotonic() + 15
        while self.process.poll() is None and time.monotonic() < deadline:
            self.pump()
        require(self.process.poll() == 0, "Login PTY did not exit0 after /quit")
        require(self.ssh_children and self.sockets, "Did not observe real SSH children and native adapter sockets")
        for pid, started in self.ssh_children:
            info = native.process_info(pid)
            require(info is None or info[1] != started, "Owned SSH process survived /quit")
        require(all(not path.exists() and not path.parent.exists() for path in self.sockets),
                "Local native adapter socket/directory survived /quit")
