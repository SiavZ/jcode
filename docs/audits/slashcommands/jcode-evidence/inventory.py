#!/usr/bin/env python3
# Purpose: Report command registration, behavior and source hits in Markdown or JSON.
# Invariants: Require a complete native descriptor list and retain only the first handler hit per file.
# Outbound module/file tree:
# docs/audits/slashcommands/jcode-evidence/inventory.py
# ├── crates/jcode-protocol/src/command/native/entries.rs
# ├── external: collections [runtime]
# ├── external: git [runtime]
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: re [runtime]
# ├── external: subprocess [runtime]
# └── external: sys [runtime]
"""Read-only source inventory. Run from repository root. Outputs Markdown or JSON."""
import collections, json, pathlib, re, subprocess, sys
root = pathlib.Path(__file__).resolve().parents[4]
registry = root / 'crates/jcode-protocol/src/command/native/entries.rs'
text = registry.read_text()
pattern = r'(?m)^[ \t]*D::(public|remote|hidden)\(\s*"([^"]+)"\s*,\s*("(?:[^"\\]|\\.)*"|EFFORT_HELP)\s*,?\s*\)'
commands = list(re.finditer(pattern, text))
if not commands or len(commands) != len(re.findall(r'(?m)^[ \t]*D::', text)):
    raise ValueError(f'Unrecognized native command registry in {registry}')
rows = []
files = sorted((root / 'crates/jcode-tui/src/tui/app').glob('*.rs'))
files += sorted((root / 'crates/jcode-tui/src/tui/app/remote').glob('*.rs'))
files = [p for p in files if 'test' not in p.name and p.name not in ['commands_dispatch.rs'] and 'preview' not in p.name]
hits = collections.defaultdict(list)
for p in files:
    seen = set()
    for n, source in enumerate(p.read_text().splitlines(), 1):
        if '"/' not in source or source.lstrip().startswith(('//', 'assert', '(', '"')):
            continue
        for name in re.findall(r'"(/[^"\s]+)(?=[" ])', source):
            if name not in seen:
                hits[name].append((str(p.relative_to(root)), n))
                seen.add(name)
for m in commands:
    kind, name, desc = m.groups()
    desc = json.loads(desc) if desc.startswith('"') else 'Show or set provider-supported reasoning effort'
    line = text[:m.start()].count('\n') + 1
    rows.append(dict(name=name, registration=kind, behavior=desc, registry_line=line, source_hits=hits[name]))
if '--json' in sys.argv:
    observed_commit = subprocess.check_output(['git', '-C', str(root), 'rev-parse', 'HEAD'], text=True).strip()
    print(json.dumps({'commit':observed_commit,'counts':dict(collections.Counter(r['registration'] for r in rows)), 'total':len(rows),'commands':rows}, indent=2))
else:
    print('| Name | Visibility | Registered behavior | Handler evidence |')
    print('| --- | --- | --- | --- |')
    base = str(root) + '/'
    for r in rows:
        sources = r['source_hits'][:2]
        links = ', '.join(f'[{p.split("/")[-1]}:{n}]({base}{p}:{n})' for p,n in sources)
        reg = f'[{r["registration"]}]({registry}:{r["registry_line"]})'
        behavior = r['behavior'].replace('|', '\\|')
        print(f'| `{r["name"]}` | {reg} | {behavior} | {links or "Connected-client route, see route matrix"} |')
