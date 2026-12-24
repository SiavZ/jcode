# Purpose: Read the root crate modules with their size, facade state and references.
# Invariants: Test-only references are left out of the dependency graph.
# Outbound module/file tree:
# scripts/root_crate_modules.py
# ├── external: collections [runtime]
# ├── external: os [runtime]
# └── external: re [runtime]
"""Read the root crate modules, their size, facade state and references."""

from __future__ import annotations

import os
import re
from collections import defaultdict

SRC = os.path.join(os.path.dirname(__file__), "..", "src")
SRC = os.path.normpath(SRC)

CRATE_RE = re.compile(r"\bcrate::([a-z_][a-z0-9_]*)")
FACADE_RE = re.compile(r"pub use jcode_[a-z0-9_]+::")
# `use crate::...;` statement body (may span lines); group 1 is everything
# between `crate::` and the terminating `;`.
USE_CRATE_RE = re.compile(r"\buse\s+crate::([^;]*);", re.DOTALL)


def _split_top_level(body: str) -> list[str]:
    """Split a brace-group body on top-level commas (ignoring nested braces)."""
    parts: list[str] = []
    depth = 0
    cur = []
    for ch in body:
        if ch == "{":
            depth += 1
            cur.append(ch)
        elif ch == "}":
            depth -= 1
            cur.append(ch)
        elif ch == "," and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    if cur:
        parts.append("".join(cur))
    return [p.strip() for p in parts if p.strip()]


def _module_imports(joined: str):
    """Parse `use crate::...;` statements in `joined` source text.

    Returns (group_edge_counts, alias_set):
      * group_edge_counts: target module -> number of grouped-import references
        that `CRATE_RE` cannot see (because `{` immediately follows `crate::`).
        Non-grouped `use crate::name...;` imports are intentionally left to
        `CRATE_RE` so we never double count.
      * alias_set: module names brought into local scope as a bare `name::`
        path prefix (so later bare `name::` usages can be attributed).
    """
    group_edges: dict[str, int] = defaultdict(int)
    aliases: set[str] = set()
    ident = re.compile(r"^[a-z_][a-z0-9_]*$")
    for m in USE_CRATE_RE.finditer(joined):
        rest = m.group(1).strip()
        if rest.startswith("{"):
            # Grouped import: `use crate::{a, b, c::Foo, d::{self, X}};`
            inner = rest[1 : rest.rfind("}")] if "}" in rest else rest[1:]
            for entry in _split_top_level(inner):
                if entry in ("self", "*"):
                    continue
                head = entry.split("::", 1)[0].split(" as ")[0].strip()
                if not ident.match(head):
                    continue
                group_edges[head] += 1
                # Bare `head` (no `::`) or `head::{self...}` brings `head` itself
                # into scope as a usable module path prefix.
                if "::" not in entry:
                    aliases.add(head)
                elif re.match(rf"^{re.escape(head)}::\{{\s*self\b", entry):
                    aliases.add(head)
        else:
            # Non-grouped: `use crate::name;`, `name::Item`, `name::{...}`,
            # `name as X`. CRATE_RE already counts the `crate::name` edge, so we
            # only track whether `name` becomes a bare path alias here.
            head = rest.split("::", 1)[0].split(" as ")[0].strip()
            if not ident.match(head):
                continue
            if "::" not in rest:
                aliases.add(head)
            elif re.match(rf"^{re.escape(head)}::\{{\s*self\b", rest):
                aliases.add(head)
    return dict(group_edges), aliases


def top_level_modules() -> dict[str, list[str]]:
    """Return {module_name: [file paths]} for each top-level module.

    A module `foo` may be backed by `src/foo.rs`, `src/foo/` (dir), or BOTH (a
    facade `foo.rs` that re-exports a crate plus a small local `foo/` submodule).
    We collect all backing files under one logical module and remember the
    canonical entry file (the `.rs` sibling, else `foo/mod.rs`).
    """
    mods: dict[str, list[str]] = {}
    entries: dict[str, str] = {}
    dir_entries: dict[str, str] = {}
    for entry in sorted(os.listdir(SRC)):
        path = os.path.join(SRC, entry)
        if entry.endswith(".rs") and os.path.isfile(path):
            name = entry[:-3]
            if name in ("lib", "main"):
                continue
            mods.setdefault(name, []).append(path)
            entries[name] = path  # foo.rs is always the canonical entry
        elif os.path.isdir(path):
            files = []
            for root, _dirs, fnames in os.walk(path):
                for fn in fnames:
                    if fn.endswith(".rs"):
                        files.append(os.path.join(root, fn))
            if files:
                mods.setdefault(entry, []).extend(sorted(files))
                modrs = os.path.join(path, "mod.rs")
                dir_entries[entry] = modrs if os.path.exists(modrs) else sorted(files)[0]
    # Canonical entry: prefer the `.rs` sibling; fall back to the dir entry.
    for name, dir_entry in dir_entries.items():
        entries.setdefault(name, dir_entry)
    # stash entries on the function for the caller
    top_level_modules.entries = entries  # type: ignore[attr-defined]
    return mods


def loc(files: list[str]) -> int:
    total = 0
    for f in files:
        try:
            with open(f, encoding="utf-8", errors="ignore") as fh:
                total += sum(1 for _ in fh)
        except OSError:
            pass
    return total


def facade_ratio(name: str) -> tuple[float, int, int]:
    """Return (re-export ratio, facade_lines, code_lines) for the entry file.

    A high ratio means the module's public surface mostly lives in a crate
    already; a low ratio means real local logic still lives in the root crate.
    """
    entry = getattr(top_level_modules, "entries", {}).get(name)
    if entry is None or not os.path.exists(entry):
        return (0.0, 0, 0)
    try:
        with open(entry, encoding="utf-8", errors="ignore") as fh:
            text = fh.read()
    except OSError:
        return (0.0, 0, 0)
    code_lines = [
        ln.strip()
        for ln in text.splitlines()
        if ln.strip()
        and not ln.strip().startswith("//")
        and not ln.strip().startswith("#![")
        and not ln.strip().startswith("#[")
    ]
    if not code_lines:
        return (0.0, 0, 0)
    facade_lines = [ln for ln in code_lines if FACADE_RE.search(ln)]
    return (len(facade_lines) / len(code_lines), len(facade_lines), len(code_lines))


def classify_facade(name: str, total_loc: int = 0) -> str:
    """fully | thick | none.

    fully: entry is essentially just re-exports (already a crate facade).
    thick: re-exports a crate but keeps a small residual of local API/logic.
    none:  no crate re-export, OR a large module whose bulk still lives locally
           (a re-export line in mod.rs does not make a 30K-line dir a facade).
    """
    ratio, facade_lines, code_lines = facade_ratio(name)
    if facade_lines == 0:
        return "none"
    # A large module still carries its weight in-root regardless of a convenience
    # re-export in its entry file; only small modules can be "extracted enough".
    if total_loc > 600:
        return "none"
    # Mostly re-exports, only a tiny tail of local helpers -> fully extracted.
    if ratio >= 0.5 or code_lines <= max(8, facade_lines + 4):
        return "fully"
    return "thick"


def is_facade(name: str, files: list[str]) -> bool:
    # "Extracted enough" to no longer count as a real in-root blocker for bulk.
    return classify_facade(name, loc(files)) == "fully"


def outbound_refs(files: list[str], self_name: str, exclude_tests: bool = True):
    """Return (ref_set, ref_counts) for `crate::<mod>` references.

    For crate-split planning we care about the *library* dependency graph, so by
    default we skip test-only files (`*_tests.rs`, `tests.rs`) and lines guarded
    by an immediately-preceding `#[cfg(test)]`. Test deps would become
    dev-dependencies and do not constrain how the lib is split into crates.

    ref_counts maps target module -> number of referencing lines, used as an edge
    weight: a cheap edge (few references) is easy to invert/cut to break a cycle.
    """
    counts: dict[str, int] = defaultdict(int)
    for f in files:
        base = os.path.basename(f)
        if exclude_tests and (base == "tests.rs" or base.endswith("_tests.rs")):
            continue
        try:
            with open(f, encoding="utf-8", errors="ignore") as fh:
                lines = fh.readlines()
        except OSError:
            continue
        in_test_block = False
        test_block_depth = 0
        depth = 0
        pending_cfg_test = False
        code_lines: list[str] = []
        for ln in lines:
            stripped = ln.strip()
            if exclude_tests and stripped.startswith("#[cfg(test)]"):
                pending_cfg_test = True
                continue
            if exclude_tests and pending_cfg_test and "{" in ln:
                in_test_block = True
                test_block_depth = depth
                pending_cfg_test = False
            if in_test_block:
                depth += ln.count("{") - ln.count("}")
                if depth <= test_block_depth:
                    in_test_block = False
                continue
            depth += ln.count("{") - ln.count("}")
            code_lines.append(ln)
            for m in CRATE_RE.finditer(ln):
                counts[m.group(1)] += 1
        # Grouped `use crate::{...}` edges (invisible to CRATE_RE) and bare
        # `alias::` usages from imported module aliases. Without this, any
        # module pulled in via a grouped import (e.g. `use crate::{id, tui};`)
        # and then referenced as `tui::App` would be entirely uncounted,
        # badly undercounting edge weights for crate-split planning.
        joined = "".join(code_lines)
        group_edges, aliases = _module_imports(joined)
        for name, c in group_edges.items():
            counts[name] += c
        aliases.discard(self_name)
        if aliases:
            alias_re = re.compile(
                r"(?<![\w:])(" + "|".join(re.escape(a) for a in sorted(aliases)) + r")::"
            )
            for ln in code_lines:
                if ln.lstrip().startswith("use "):
                    continue
                for m in alias_re.finditer(ln):
                    counts[m.group(1)] += 1
    counts.pop(self_name, None)
    return set(counts), dict(counts)
