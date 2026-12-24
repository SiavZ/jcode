# Purpose: Find dependency cycles between root crate modules and order them for cutting.
# Invariants: The functions depend only on the graph they are given.
# Outbound module/file tree:
# scripts/root_crate_cycles.py
# └── external: sys [runtime]
"""Graph algorithms for the root crate dependency cycles."""

from __future__ import annotations


def strongly_connected_components(graph: dict[str, set[str]]) -> list[list[str]]:
    """Tarjan's SCC over the module dependency graph.

    A component with >1 node (or a self-loop) is a dependency cycle: those
    modules cannot be split into separate crates without first breaking the
    cycle (e.g. by extracting a shared trait/interface crate). Returned in
    reverse-topological order (leaves first).
    """
    index_counter = [0]
    stack: list[str] = []
    on_stack: dict[str, bool] = {}
    index: dict[str, int] = {}
    lowlink: dict[str, int] = {}
    result: list[list[str]] = []

    import sys as _sys

    _sys.setrecursionlimit(10000)

    def strongconnect(v: str) -> None:
        index[v] = index_counter[0]
        lowlink[v] = index_counter[0]
        index_counter[0] += 1
        stack.append(v)
        on_stack[v] = True
        for w in sorted(graph.get(v, ())):
            if w not in index:
                strongconnect(w)
                lowlink[v] = min(lowlink[v], lowlink[w])
            elif on_stack.get(w):
                lowlink[v] = min(lowlink[v], index[w])
        if lowlink[v] == index[v]:
            comp = []
            while True:
                w = stack.pop()
                on_stack[w] = False
                comp.append(w)
                if w == v:
                    break
            result.append(comp)

    for v in sorted(graph):
        if v not in index:
            strongconnect(v)
    return result


def eades_order(nodes, out_edges):
    """Eades-Lin-Smyth greedy heuristic returning a vertex order that minimizes
    backward edges (an approximate minimum feedback arc set)."""
    remaining = set(nodes)
    in_w = {n: 0 for n in nodes}
    out_w = {n: 0 for n in nodes}
    for u in nodes:
        for v, w in out_edges[u].items():
            out_w[u] += w
            in_w[v] += w
    left = []
    right = []
    # Work on mutable copies of degrees.
    while remaining:
        # Remove sinks (no outgoing within remaining) to the right.
        changed = True
        while changed:
            changed = False
            for n in list(remaining):
                if all(v not in remaining for v in out_edges[n]):
                    right.insert(0, n)
                    remaining.discard(n)
                    changed = True
            for n in list(remaining):
                if all(u not in remaining for u in nodes if n in out_edges[u]):
                    # source (no incoming within remaining) to the left
                    left.append(n)
                    remaining.discard(n)
                    changed = True
        if not remaining:
            break
        # Pick the node maximizing (out_w - in_w) within remaining.
        def score(n):
            o = sum(w for v, w in out_edges[n].items() if v in remaining)
            i = sum(w for u in remaining for vv, w in out_edges[u].items() if vv == n)
            return o - i
        pick = max(remaining, key=score)
        left.append(pick)
        remaining.discard(pick)
    return left + right
