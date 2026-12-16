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
# └── scripts/test_architecture.py
import argparse
from pathlib import Path

from . import headers, manifest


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
    """Rust/Python renderer refuses block licenses rather than overwriting them."""
    lines = text.splitlines(keepends=True)
    prefix = '//! ' if path.endswith('.rs') else '# '
    if path.endswith('.rs') and text.startswith('// Purpose: '):
        prefix = '// '
    comments = []
    for line in lines:
        if not line.startswith(prefix.rstrip()):
            break
        if any(word in line.lower() for word in ('copyright', 'license', 'spdx')):
            raise ValueError(path + ': preserve legal notices with manual header placement')
        comments.append(line.removeprefix(prefix).rstrip())
    if lines and (lines[0].startswith(('/*', '<!--')) or
                  (lines[0].startswith('#!') and not
                   (path.endswith('.rs') and lines[0].startswith('#![')))):
        raise ValueError(path + ': unsupported leading material, place header manually')
    result = '\n'.join(prefix + line for line in headers.expected(path, node, consumers)) + '\n'
    return result + ''.join(lines[generated_lines(comments):])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument('--ownership', type=Path, default=Path('architecture/module-ownership.json'))
    parser.add_argument('--write', action='store_true')
    parser.add_argument('paths', nargs='+')
    args = parser.parse_args(argv)
    root = args.root.resolve()
    files = manifest.load(root / args.ownership)['files']
    for path in args.paths:
        if not manifest.valid_path(path) or path not in files:
            raise ValueError('unregistered or unsafe path: ' + path)
        target = root / path
        if target.is_symlink() or any(p.is_symlink() for p in target.parents if root in p.parents):
            raise ValueError('symlink source path: ' + path)
        output = render(target.read_text(), path, files[path], manifest.inbound(files, path))
        if args.write:
            target.write_text(output)
        else:
            print(output, end='')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
