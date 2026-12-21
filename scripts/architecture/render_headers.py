# Purpose: Render reviewed dependency headers for explicitly selected source files.
# Invariants: Only existing leading comments are replaced; metadata supplies all prose.
# Outbound module/file tree:
# scripts/architecture/render_headers.py
# ├── external: argparse [runtime]
# ├── external: pathlib [runtime]
# ├── scripts/architecture/headers.py
# └── scripts/architecture/manifest.py
# Inbound consuming file tree:
# scripts/architecture/render_headers.py
# ├── scripts/test_architecture.py
# └── scripts/test_architecture_formats.py
import argparse
from pathlib import Path

from . import headers, manifest

# Rendering is opt-in. Inventory also includes block-only formats and embedded fragments.
LINE_LANGUAGES = {
    '.rs': 'rust', '.py': 'python', '.sh': 'shell', '.bash': 'shell',
    '.js': 'javascript', '.jsx': 'javascript', '.mjs': 'javascript', '.cjs': 'javascript',
    '.ts': 'typescript', '.tsx': 'typescript', '.sql': 'sql', '.swift': 'swift',
    '.ps1': 'powershell', '.nix': 'nix', '.c': 'c', '.h': 'c', '.cpp': 'cpp',
    '.go': 'go', '.rb': 'ruby', '.proto': 'protobuf', '.tla': 'tla',
    '.t': 'perl', '.lean': 'lean',
}


def generated_lines(comments):
    """Follow the old trees to their final branches, even if the new edges differ."""
    if (len(comments) < 5 or not comments[0].startswith('Purpose: ')
            or not comments[1].startswith('Invariants: ')):
        return 0
    end = 2
    for title in ('Outbound module/file tree:', 'Inbound consuming file tree:'):
        if comments[end:end + 2] != [title, comments[3]]:
            break
        branch = end + 2
        while branch < len(comments) and comments[branch].startswith('├── '):
            branch += 1
        if branch == len(comments) or not comments[branch].startswith('└── '):
            break
        end = branch + 1
    return end if end > 2 else 0


def render(text, path, node, consumers):
    """Only replace complete generated trees in known line-comment formats."""
    lines = text.splitlines(keepends=True)
    file = Path(path)
    language = LINE_LANGUAGES.get(file.suffix.lower())
    if path.endswith('.lean.in'):
        language = 'lean'
    elif file.name == 'Dockerfile':
        language = 'dockerfile'
    elif (path.startswith('.github/workflows/') and file.suffix in ('.yml', '.yaml')
          and node.get('classification') == 'code' and node.get('language') == 'yaml'):
        language = 'yaml'
    elif not file.suffix and text.startswith('#!'):
        if 'python' in lines[0]:
            language = 'python'
        elif any(s in lines[0] for s in ('/sh', 'bash', 'zsh')):
            language = 'shell'
    if language is None:
        raise ValueError(path + ': unsupported header format')
    if any(not manifest.valid_path(p) or '\0' in p for p in consumers):
        raise ValueError(path + ': unsafe inbound consumer path')

    start = 1 if headers.shebang(text, language) else 0
    if language == 'python':
        for i, line in enumerate(lines[:2]):
            if headers.ENCODING.match(line):
                start = i + 1
    before = ''.join(lines[:start])
    if before and not before.endswith('\n'):
        before += '\n'
    lines = lines[start:]
    prefix = headers.MARKERS[language][0] + ' '
    if language == 'rust' and lines and lines[0].startswith('// Purpose: '):
        prefix = '// '
    # Repair the old renderer's hash-prefixed trees without consuming handwritten notes.
    old_prefix = '# ' if lines and lines[0].startswith('# Purpose: ') else prefix
    comments = []
    for line in lines:
        if not line.startswith(old_prefix):
            break
        comments.append(line.removeprefix(old_prefix).rstrip())
    generated = generated_lines(comments)
    # Only existing //! trees retain that style. New metadata stays out of rustdoc and include! bodies.
    if language == 'rust' and not (generated and old_prefix == '//! '):
        prefix = '// '
    body = ''.join(lines[generated:])
    if body.startswith('<!--') or (body.startswith('/*') and language not in headers.SLASH_COMMENTS | {'sql'}):
        raise ValueError(path + ': unsupported leading material, place header manually')
    for line in headers.first_comment(body, language):
        if line.startswith(headers.TREE_PREFIXES):
            raise ValueError(path + ': ambiguous existing dependency tree, place header manually')
        if any(word in line.lower() for word in ('copyright', 'license', 'spdx')):
            raise ValueError(path + ': preserve legal notices with manual header placement')
    expected = headers.expected(path, node, consumers)
    if any(line.splitlines() != [line] for line in expected):
        raise ValueError(path + ': multiline header entry')
    result = '\n'.join(prefix + line for line in expected) + '\n'
    return before + result + body


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument('--ownership', type=Path, default=Path('architecture/module-ownership.json'))
    parser.add_argument('--write', action='store_true')
    parser.add_argument('paths', nargs='+')
    args = parser.parse_args(argv)
    root = args.root.resolve()
    files = manifest.load(root / args.ownership)['files']
    inbound = manifest.inbound_index(files)
    for path in args.paths:
        if not manifest.valid_path(path) or path not in files:
            raise ValueError('unregistered or unsafe path: ' + path)
        target = root / path
        if target.is_symlink() or any(p.is_symlink() for p in target.parents if root in p.parents):
            raise ValueError('symlink source path: ' + path)
        output = render(target.read_bytes().decode('utf-8'), path, files[path], inbound.get(path, []))
        if args.write:
            target.write_bytes(output.encode('utf-8'))
        else:
            print(output, end='')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
