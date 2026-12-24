# Purpose: Sample one process from /proc and keep its resource high-water marks.
# Invariants: A process that ended stops the sampling without an error.
# Outbound module/file tree:
# scripts/spawn_process_monitor.py
# ├── external: dataclasses [runtime]
# ├── external: os [runtime]
# ├── external: re [runtime]
# └── external: time [runtime]
"""Sample one process from /proc and keep its resource high-water marks."""

from __future__ import annotations

import os
import re
import time
from dataclasses import dataclass

CLK_TCK = os.sysconf("SC_CLK_TCK") if hasattr(os, "sysconf") else 100
PAGE_SIZE = os.sysconf("SC_PAGE_SIZE") if hasattr(os, "sysconf") else 4096


# --------------------------------------------------------------------------- #
# /proc sampling
# --------------------------------------------------------------------------- #
def _read(path: str) -> str | None:
    try:
        with open(path, "r") as fh:
            return fh.read()
    except OSError:
        return None


def _status_kib(status: str, key: str) -> int | None:
    m = re.search(rf"^{re.escape(key)}\s+(\d+)\s*kB", status, re.MULTILINE)
    return int(m.group(1)) * 1024 if m else None


@dataclass
class ProcSample:
    """One point-in-time sample of a process from /proc/<pid>."""

    rss_bytes: int | None = None
    rss_anon_bytes: int | None = None
    rss_file_bytes: int | None = None
    peak_rss_bytes: int | None = None
    pss_bytes: int | None = None
    swap_bytes: int | None = None
    threads: int | None = None
    fds: int | None = None
    # cumulative counters
    utime_s: float | None = None
    stime_s: float | None = None
    minflt: int | None = None
    majflt: int | None = None
    vol_ctxt: int | None = None
    nonvol_ctxt: int | None = None
    read_bytes: int | None = None
    write_bytes: int | None = None


def sample_proc(pid: int) -> ProcSample | None:
    status = _read(f"/proc/{pid}/status")
    stat = _read(f"/proc/{pid}/stat")
    if status is None or stat is None:
        return None
    s = ProcSample()
    s.rss_bytes = _status_kib(status, "VmRSS:")
    s.rss_anon_bytes = _status_kib(status, "RssAnon:")
    s.rss_file_bytes = _status_kib(status, "RssFile:")
    s.peak_rss_bytes = _status_kib(status, "VmHWM:")
    s.swap_bytes = _status_kib(status, "VmSwap:")
    tm = re.search(r"^Threads:\s+(\d+)", status, re.MULTILINE)
    s.threads = int(tm.group(1)) if tm else None

    rollup = _read(f"/proc/{pid}/smaps_rollup")
    if rollup:
        pm = re.search(r"^Pss:\s+(\d+)\s*kB", rollup, re.MULTILINE)
        s.pss_bytes = int(pm.group(1)) * 1024 if pm else None

    # /proc/<pid>/stat fields after "comm) ": index 0 == field 3 (state),
    # so field N maps to fields[N-3]. minflt=10 majflt=12 utime=14 stime=15.
    rparen = stat.rfind(")")
    if rparen != -1:
        fields = stat[rparen + 2 :].split()
        try:
            s.minflt = int(fields[10 - 3])  # field 10
            s.majflt = int(fields[12 - 3])  # field 12
            s.utime_s = int(fields[14 - 3]) / CLK_TCK  # field 14
            s.stime_s = int(fields[15 - 3]) / CLK_TCK  # field 15
        except (IndexError, ValueError):
            pass

    sched = status
    vm = re.search(r"^voluntary_ctxt_switches:\s+(\d+)", sched, re.MULTILINE)
    nm = re.search(r"^nonvoluntary_ctxt_switches:\s+(\d+)", sched, re.MULTILINE)
    s.vol_ctxt = int(vm.group(1)) if vm else None
    s.nonvol_ctxt = int(nm.group(1)) if nm else None

    io = _read(f"/proc/{pid}/io")
    if io:
        rm = re.search(r"^read_bytes:\s+(\d+)", io, re.MULTILINE)
        wm = re.search(r"^write_bytes:\s+(\d+)", io, re.MULTILINE)
        s.read_bytes = int(rm.group(1)) if rm else None
        s.write_bytes = int(wm.group(1)) if wm else None

    try:
        s.fds = len(os.listdir(f"/proc/{pid}/fd"))
    except OSError:
        s.fds = None
    return s


@dataclass
class ResourceProfile:
    """Aggregated resource utilization for one spawned process over its window."""

    wall_ms: float = 0.0
    peak_rss_bytes: int = 0
    final_rss_bytes: int = 0
    peak_rss_anon_bytes: int = 0
    peak_pss_bytes: int = 0
    peak_swap_bytes: int = 0
    peak_threads: int = 0
    peak_fds: int = 0
    cpu_user_s: float = 0.0
    cpu_sys_s: float = 0.0
    cpu_total_s: float = 0.0
    cpu_pct: float = 0.0
    minflt: int = 0
    majflt: int = 0
    vol_ctxt: int = 0
    nonvol_ctxt: int = 0
    io_read_bytes: int = 0
    io_write_bytes: int = 0
    samples: int = 0


class ProcessMonitor:
    """High-frequency sampler that tracks one pid's resource high-water marks."""

    def __init__(self, pid: int):
        self.pid = pid
        self.first: ProcSample | None = None
        self.last: ProcSample | None = None
        self.peak_rss = 0
        self.peak_rss_anon = 0
        self.peak_pss = 0
        self.peak_swap = 0
        self.peak_threads = 0
        self.peak_fds = 0
        self.start = time.perf_counter()
        self.end = self.start
        self.n = 0

    def poll(self) -> bool:
        s = sample_proc(self.pid)
        if s is None:
            return False
        self.n += 1
        self.end = time.perf_counter()
        if self.first is None:
            self.first = s
        self.last = s
        if s.rss_bytes:
            self.peak_rss = max(self.peak_rss, s.rss_bytes)
        if s.peak_rss_bytes:
            self.peak_rss = max(self.peak_rss, s.peak_rss_bytes)
        if s.rss_anon_bytes:
            self.peak_rss_anon = max(self.peak_rss_anon, s.rss_anon_bytes)
        if s.pss_bytes:
            self.peak_pss = max(self.peak_pss, s.pss_bytes)
        if s.swap_bytes:
            self.peak_swap = max(self.peak_swap, s.swap_bytes)
        if s.threads:
            self.peak_threads = max(self.peak_threads, s.threads)
        if s.fds:
            self.peak_fds = max(self.peak_fds, s.fds)
        return True

    def finalize(self) -> ResourceProfile:
        p = ResourceProfile()
        p.wall_ms = (self.end - self.start) * 1000.0
        p.samples = self.n
        p.peak_rss_bytes = self.peak_rss
        p.peak_rss_anon_bytes = self.peak_rss_anon
        p.peak_pss_bytes = self.peak_pss
        p.peak_swap_bytes = self.peak_swap
        p.peak_threads = self.peak_threads
        p.peak_fds = self.peak_fds
        if self.last:
            p.final_rss_bytes = self.last.rss_bytes or 0
        l = self.last
        if l:
            # Cumulative counters in /proc are totals since process birth. We
            # monitor from spawn, so the final absolute value IS the total
            # resource cost of the spawn (more robust than last-first, which
            # would miss work done before the first sample landed).
            if l.utime_s is not None:
                p.cpu_user_s = l.utime_s
            if l.stime_s is not None:
                p.cpu_sys_s = l.stime_s
            p.cpu_total_s = p.cpu_user_s + p.cpu_sys_s
            if p.wall_ms > 0:
                p.cpu_pct = 100.0 * p.cpu_total_s / (p.wall_ms / 1000.0)
            if l.minflt is not None:
                p.minflt = l.minflt
            if l.majflt is not None:
                p.majflt = l.majflt
            if l.vol_ctxt is not None:
                p.vol_ctxt = l.vol_ctxt
            if l.nonvol_ctxt is not None:
                p.nonvol_ctxt = l.nonvol_ctxt
            if l.read_bytes is not None:
                p.io_read_bytes = l.read_bytes
            if l.write_bytes is not None:
                p.io_write_bytes = l.write_bytes
        return p
