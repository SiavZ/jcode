# Purpose: Package the fake release and install the old version for an update rehearsal.
# Invariants: Everything is written inside the rehearsal folder.
# Outbound module/file tree:
# scripts/update_rehearsal_payload.py
# ├── Cargo.toml
# ├── external: git [runtime]
# ├── external: gzip [runtime]
# ├── external: hashlib [runtime]
# ├── external: io [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: strip [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# ├── external: tarfile [runtime]
# └── external: time [runtime]
"""Package the fake release and install the old version for an update rehearsal."""

from __future__ import annotations

import hashlib
import io
import os
import shutil
import subprocess
import sys
import tarfile
import time
from pathlib import Path

ASSET_STEM = {
    ("linux", "x86_64"): "jcode-linux-x86_64",
    ("linux", "aarch64"): "jcode-linux-aarch64",
    ("darwin", "x86_64"): "jcode-macos-x86_64",
    ("darwin", "arm64"): "jcode-macos-aarch64",
    ("darwin", "aarch64"): "jcode-macos-aarch64",
}

REPO_DIR = Path(__file__).resolve().parent.parent
MIB = 1024 * 1024


def log(msg: str) -> None:
    print(f"\x1b[36m[update-rehearsal]\x1b[0m {msg}", flush=True)


def asset_stem() -> str:
    key = (sys.platform if sys.platform != "linux" else "linux", os.uname().machine)
    if key not in ASSET_STEM:
        sys.exit(f"unsupported platform for rehearsal: {key}")
    return ASSET_STEM[key]


def default_binary() -> Path:
    candidates = [REPO_DIR / "target" / "selfdev" / "jcode", REPO_DIR / "target" / "release" / "jcode"]
    existing = [c for c in candidates if c.exists()]
    if not existing:
        sys.exit("no built jcode binary found (expected target/selfdev/jcode); run a selfdev build first")
    return max(existing, key=lambda p: p.stat().st_mtime)


def cargo_version() -> str:
    for line in (REPO_DIR / "Cargo.toml").read_text().splitlines():
        if line.startswith("version"):
            return line.split("=", 1)[1].strip().strip('"')
    return "0.1.0"


def bump(version: str, patch_delta: int) -> str:
    major, minor, patch = (int(x) for x in version.split(".")[:3])
    return f"{major}.{minor}.{max(0, patch + patch_delta)}"


def git_short_hash() -> str:
    try:
        return subprocess.check_output(["git", "rev-parse", "--short", "HEAD"], cwd=REPO_DIR, text=True).strip()
    except Exception:
        return "rehearsal"


def wrapper_script(version: str, payload_name: str) -> str:
    # Mirrors the fast-release wrapper produced by scripts/lib/quick_release_fast.sh.
    return f"""#!/usr/bin/env sh
set -eu
export JCODE_RUNTIME_RELEASE_SEMVER="{version}"
export JCODE_RUNTIME_RELEASE_GIT_HASH="{git_short_hash()}"
export JCODE_RUNTIME_RELEASE_GIT_DATE="rehearsal"
export JCODE_RUNTIME_RELEASE_GIT_TAG="v{version}"
self=$0
while [ -L "$self" ]; do
    link=$(readlink -- "$self")
    case $link in
        /*) self=$link ;;
        *) self=$(dirname -- "$self")/$link ;;
    esac
done
self_dir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
exec "$self_dir/{payload_name}" "$@"
"""


def link_or_copy(src: Path, dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    if dst.exists():
        dst.unlink()
    try:
        os.link(src, dst)
    except OSError:
        shutil.copy2(src, dst)


def prepare_payload(binary: Path, cache_dir: Path, strip: bool) -> Path:
    """Snapshot (and strip, like real releases) the binary once per build."""
    st = binary.stat()
    key = f"{st.st_size}-{int(st.st_mtime)}-{'s' if strip else 'u'}"
    payload = cache_dir / f"payload-{key}.bin"
    if payload.exists():
        return payload
    for stale in cache_dir.glob("payload-*.bin"):
        stale.unlink()
    for stale in cache_dir.glob("release-*.tar.gz"):
        stale.unlink()
    cache_dir.mkdir(parents=True, exist_ok=True)
    tmp = payload.with_suffix(".tmp")
    log(f"snapshotting {binary} ({st.st_size / MIB:.0f} MiB)" + (" and stripping" if strip else ""))
    shutil.copy2(binary, tmp)
    if strip and shutil.which("strip"):
        subprocess.run(["strip", "--strip-unneeded", str(tmp)], check=False)
    tmp.chmod(0o755)
    tmp.rename(payload)
    return payload


def build_release_tarball(payload: Path, version: str, stem: str, cache_dir: Path) -> Path:
    wrapper = wrapper_script(version, f"{stem}.bin").encode()
    tag = hashlib.sha256(wrapper).hexdigest()[:8]
    tarball = cache_dir / f"release-{payload.stem}-{version}-{tag}.tar.gz"
    if tarball.exists():
        return tarball
    for stale in cache_dir.glob(f"release-{payload.stem}-{version}-*"):
        stale.unlink()
    log(f"packaging fake release v{version} (one-time per build, gzip -1)")
    tmp = tarball.with_suffix(".tmp")
    with open(tmp, "wb") as raw:
        gz = subprocess.Popen(["gzip", "-1", "-c"], stdin=subprocess.PIPE, stdout=raw)
        with tarfile.open(fileobj=gz.stdin, mode="w|") as tar:
            info = tarfile.TarInfo(stem)
            info.size = len(wrapper)
            info.mode = 0o755
            info.mtime = int(time.time())
            tar.addfile(info, io.BytesIO(wrapper))
            tar.add(payload, arcname=f"{stem}.bin")
        gz.stdin.close()
        if gz.wait() != 0:
            sys.exit("gzip failed while packaging fake release")
    tmp.rename(tarball)
    return tarball


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(4 * MIB), b""):
            h.update(chunk)
    return h.hexdigest()


def install_old_version(home: Path, payload: Path, version: str, stem: str) -> Path:
    builds = home / "builds"
    vdir = builds / "versions" / version
    vdir.mkdir(parents=True)
    link_or_copy(payload, vdir / f"{stem}.bin")
    wrapper = vdir / "jcode"
    wrapper.write_text(wrapper_script(version, f"{stem}.bin"))
    wrapper.chmod(0o755)
    for channel in ("stable", "current", "shared-server"):
        (builds / channel).mkdir(parents=True)
        (builds / channel / "jcode").symlink_to(wrapper)
        (builds / f"{channel}-version").write_text(version)
    (home / "bin").mkdir()
    (home / "bin" / "jcode").symlink_to(builds / "current" / "jcode")
    return home / "bin" / "jcode"
