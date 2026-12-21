# Purpose: Count physical source lines without decoding or dropping inline tests.
# Invariants: LF terminates a line; a final non-LF byte adds one line.
# Outbound module/file tree:
# scripts/architecture/physical_lines.py
# └── external: pathlib [runtime]
# Inbound consuming file tree:
# scripts/architecture/physical_lines.py
# ├── scripts/architecture/inventory.py
# ├── scripts/architecture/ledger.py
# ├── scripts/architecture/scope.py
# ├── scripts/test_architecture.py
# └── scripts/test_architecture_formats.py
from __future__ import annotations
from pathlib import Path

LANGUAGES = {
    '.rs': 'rust', '.py': 'python', '.sh': 'shell', '.bash': 'shell',
    '.js': 'javascript', '.mjs': 'javascript', '.cjs': 'javascript',
    '.ts': 'typescript', '.tsx': 'typescript', '.jsx': 'javascript',
    '.sql': 'sql', '.swift': 'swift', '.ps1': 'powershell', '.nix': 'nix',
    '.html': 'html', '.css': 'css', '.c': 'c', '.h': 'c', '.cpp': 'cpp',
    '.go': 'go', '.rb': 'ruby', '.proto': 'protobuf', '.inc': 'embedded-source', '.tla': 'tla',
    '.t': 'perl', '.lean': 'lean',
}
DATA_SUFFIXES = {
    '.md', '.json', '.toml', '.yml', '.yaml', '.txt', '.lock', '.png', '.mp4',
    '.svg', '.jsonl', '.gitkeep', '.gitignore', '.service', '.timer', '.tsv',
    '.sse', '.patch', '.icns', '.gif', '.gitattributes', '.ico', '.pdf', '.desktop',
    '.ndjson', '.cfg', '.path', '.cron', '.conf',
}


def physical_lines(data: bytes) -> int:
    """CRLF counts once. Bare CR is data, unlike bytes.splitlines()."""
    return data.count(b'\n') + int(bool(data) and not data.endswith(b'\n'))


def language(path: str, data: bytes) -> str | None:
    if path.endswith('.lean.in'):
        return 'lean'
    if Path(path).name == "Dockerfile":
        return "dockerfile"
    suffix = Path(path).suffix.lower()
    if suffix in LANGUAGES:
        return LANGUAGES[suffix]
    first = data.split(b'\n', 1)[0]
    if first.startswith(b'#!'):
        if b'python' in first:
            return 'python'
        if any(shell in first for shell in (b'/sh', b'bash', b'zsh')):
            return 'shell'
    return None
