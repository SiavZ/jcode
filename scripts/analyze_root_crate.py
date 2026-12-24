#!/usr/bin/env python3
# Purpose: Rank the root crate modules to plan a bottom-up crate split.
# Invariants: Static analysis only; nothing is built or changed.
# Outbound module/file tree:
# scripts/analyze_root_crate.py
# ├── external: collections [runtime]
# ├── external: json [runtime]
# ├── external: sys [runtime]
# ├── scripts/root_crate_cycles.py
# └── scripts/root_crate_modules.py
"""Analyze the monolithic root `jcode` crate to plan a bottom-up split.

For every top-level module under src/ (a `foo.rs` file or a `foo/` dir) it
computes:
  - loc: total lines of Rust (incl. submodules for dir modules)
  - facade: whether it is already just `pub use jcode_*::*;`
  - inbound: how many *other* top-level modules reference `crate::<mod>`
  - outbound: which other in-root (non-facade) modules it references

The goal is to find low-coupling, high-line-count leaves to extract next, and
to compute a topological-ish extraction order (extract modules whose in-root
outbound deps are already crates/facades first).

Pure static analysis: safe to run while builds are in progress.
"""
from __future__ import annotations
import sys
import json
from collections import defaultdict

from root_crate_modules import classify_facade, loc, outbound_refs, top_level_modules
from root_crate_cycles import eades_order, strongly_connected_components


def main() -> int:
    mods = top_level_modules()
    names = set(mods)

    info = {}
    for name, files in mods.items():
        module_loc = loc(files)
        refs, ref_counts = outbound_refs(files, name)
        info[name] = {
            "loc": module_loc,
            "facade": classify_facade(name, module_loc) == "fully",
            "facade_class": classify_facade(name, module_loc),
            "outbound": refs,
            "ref_counts": ref_counts,
        }

    # inbound: count of other modules referencing crate::<name>
    inbound = defaultdict(set)
    for name, meta in info.items():
        for dep in meta["outbound"]:
            if dep in names and dep != name:
                inbound[dep].add(name)

    # "in-root blockers": outbound deps that are still real in-root modules with
    # substantive local logic. A `thick` facade (re-exports a crate + a tiny tail
    # of local helpers) is NOT a bulk blocker: its weight already moved to a crate.
    def is_blocker(dep: str) -> bool:
        return dep in names and info[dep]["facade_class"] == "none"

    for name, meta in info.items():
        blockers = {d for d in meta["outbound"] if is_blocker(d) and d != name}
        meta["in_root_blockers"] = blockers
        meta["inbound_count"] = len(inbound.get(name, ()))

    extractable_now = sorted(
        (
            n
            for n, m in info.items()
            if m["facade_class"] == "none"
            and not n.endswith("_tests")
            and not m["in_root_blockers"]
        ),
        key=lambda n: -info[n]["loc"],
    )

    if "--json" in sys.argv:
        out = {
            n: {
                "loc": m["loc"],
                "facade_class": m["facade_class"],
                "inbound": m["inbound_count"],
                "in_root_blockers": sorted(m["in_root_blockers"]),
            }
            for n, m in info.items()
        }
        print(json.dumps({"modules": out, "extractable_now": extractable_now}, indent=2))
        return 0

    total = sum(m["loc"] for m in info.values())
    nonfacade = sum(m["loc"] for m in info.values() if m["facade_class"] == "none")
    thick = sum(m["loc"] for m in info.values() if m["facade_class"] == "thick")
    print(f"root crate total loc (top-level modules): {total}")
    print(f"  fully in-root (no crate yet):           {nonfacade}")
    print(f"  thick facades (crate + residual local): {thick}")
    print(f"  fully-facade loc:                       {total - nonfacade - thick}")
    print()
    print(f"{'module':24} {'loc':>7} {'fac':>5} {'in':>4}  in-root blockers")
    print("-" * 90)
    for n in sorted(info, key=lambda n: -info[n]["loc"]):
        m = info[n]
        if m["facade_class"] == "fully" or n.endswith("_tests"):
            continue
        blk = ", ".join(sorted(m["in_root_blockers"])) or "-- (none: extractable now)"
        print(f"{n:24} {m['loc']:>7} {m['facade_class']:>5} {m['inbound_count']:>4}  {blk}")
    print()
    print("=== Extractable now (no in-root blockers), largest first ===")
    for n in extractable_now:
        print(f"  {n:24} {info[n]['loc']:>7} loc, inbound={info[n]['inbound_count']}")

    # SCC analysis over the in-root dependency graph (only real, non-fully-facade
    # modules count as nodes/edges). Multi-node components are dependency cycles
    # that must be broken before those modules can become independent crates.
    graph = {
        n: {d for d in m["outbound"] if d in info and info[d]["facade_class"] != "fully" and d != n}
        for n, m in info.items()
        if m["facade_class"] != "fully"
    }
    sccs = strongly_connected_components(graph)
    cycles = [c for c in sccs if len(c) > 1]
    cycles.sort(key=lambda c: -sum(info[n]["loc"] for n in c))
    print()
    print("=== Dependency cycles (SCCs > 1 node) — must break before clean split ===")
    if not cycles:
        print("  (none: the in-root module graph is already a DAG)")
    for c in cycles:
        cloc = sum(info[n]["loc"] for n in c)
        member_str = ", ".join(sorted(c, key=lambda n: -info[n]["loc"]))
        print(f"  [{len(c)} modules, {cloc} loc] {member_str}")

    # For the largest cycle, suggest the cheapest edges to cut/invert to make it
    # acyclic (a feedback arc set). We use Eades' greedy linear-arrangement
    # heuristic to get a vertex order, then report edges that go "backwards" in
    # that order, weighted by reference count (cheap edges = easy refactors).
    if cycles:
        big = max(cycles, key=lambda c: sum(info[n]["loc"] for n in c))
        sub = set(big)
        # Build weighted subgraph restricted to the cycle.
        out_edges = {
            n: {d: info[n]["ref_counts"].get(d, 1) for d in info[n]["outbound"] if d in sub and d != n}
            for n in big
        }
        order = eades_order(big, out_edges)
        pos = {n: i for i, n in enumerate(order)}
        back_edges = []
        for u in big:
            for v, w in out_edges[u].items():
                if pos[v] < pos[u]:  # edge points backwards => part of feedback set
                    back_edges.append((w, u, v))
        back_edges.sort()  # cheapest first
        total_back = sum(w for w, _u, _v in back_edges)
        print()
        print(
            f"=== Feedback arc set for the {len(big)}-module cycle "
            f"({len(back_edges)} back-edges, {total_back} refs to invert) ==="
        )
        print("    Invert/cut these edges (cheapest first) to make the cycle a DAG:")
        limit = 1000 if "--full" in sys.argv else 30
        for w, u, v in back_edges[:limit]:
            print(f"  {u} -> {v}   ({w} refs)")
        if len(back_edges) > limit:
            print(f"  ... and {len(back_edges) - limit} more (use --full to list all)")

        # Per-node eviction cost: a module only leaves the SCC once ALL of its
        # out-edges into the cycle are cut. Rank cycle members by how few/cheap
        # those out-edges are -- those are the cheapest modules to evict next
        # (turning the SCC strictly smaller, which is what shrinks the largest
        # compile unit). For each node, list its in-cycle out-edges.
        evict = []
        for n in big:
            edges = sorted(
                ((w, d) for d, w in out_edges[n].items()),
                key=lambda x: (x[0], x[1]),
            )
            n_edges = len(edges)
            total_w = sum(w for w, _ in edges)
            evict.append((n_edges, total_w, n, edges))
        evict.sort(key=lambda x: (x[0], x[1], -info[x[2]]["loc"]))
        print()
        print(
            "=== Cheapest modules to evict next from the cycle "
            "(fewest in-cycle out-edges first) ==="
        )
        print("    A module leaves the SCC once all these out-edges are inverted/cut:")
        ev_limit = 1000 if "--full" in sys.argv else 12
        for n_edges, total_w, n, edges in evict[:ev_limit]:
            tgt = ", ".join(f"{d}({w})" for w, d in edges) or "-- (none)"
            print(
                f"  {n:<20} {info[n]['loc']:>7} loc  "
                f"{n_edges} edges / {total_w} refs -> {tgt}"
            )
        if len(evict) > ev_limit:
            print(f"  ... and {len(evict) - ev_limit} more (use --full to list all)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
