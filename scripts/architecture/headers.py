# Purpose: Verify first-comment purpose and exact direct dependency trees.
# Invariants: Header text is reviewed metadata, never inferred from filenames.
# Outbound module/file tree:
# scripts/architecture/headers.py
# ├── external: re [runtime]
# └── external: urllib.parse [runtime]
# Inbound consuming file tree:
# scripts/architecture/headers.py
# ├── scripts/architecture/check.py
# ├── scripts/architecture/render_headers.py
# ├── scripts/architecture/scope.py
# ├── scripts/test_architecture.py
# └── scripts/test_architecture_formats.py
import re
from urllib.parse import quote

ENCODING = re.compile(r'^[ \t\f]*#.*?coding[:=][ \t]*[-\w.]+')
SLASH_COMMENTS = {'javascript', 'typescript', 'swift', 'c', 'cpp', 'go', 'protobuf'}
MARKERS = {
    **dict.fromkeys(('python', 'shell', 'powershell', 'nix', 'ruby', 'perl', 'dockerfile', 'yaml'), ('#',)),
    **dict.fromkeys(SLASH_COMMENTS, ('//',)),
    'rust': ('//!', '///', '//'), 'sql': ('--',), 'lean': ('--',), 'tla': ('\\*',),
}
TREE_PREFIXES = ('├──', '└──', 'Inbound consuming', 'Outbound module')
GROUP_WIDTH = 120  # Leave eight columns for the comment and branch markers.


def shebang(line, language):
    return line.startswith('#!') and (
        language in ('javascript', 'typescript', 'swift', 'python', 'shell', 'ruby', 'perl', 'powershell')
        or (language == 'rust' and not line.startswith('#![')))


def first_comment(text: str, language: str) -> list[str]:
    """Read only leading comments after optional shebang/encoding and license.

    Block comments are accepted for C-family, CSS and HTML. A license may
    precede Purpose inside the same leading comment sequence. Code cannot.
    """
    lines = text.splitlines()
    result = []
    block = None
    markers = MARKERS.get(language, ())
    opener = None
    if language in SLASH_COMMENTS or language in ('rust', 'css', 'sql', 'nix'):
        opener = ('/*', '*/')
    elif language == 'html':
        opener = ('<!--', '-->')
    for index, raw in enumerate(lines):
        line = raw.strip()
        if index == 0 and shebang(raw, language):
            continue
        if language == 'python' and index < 2 and ENCODING.match(raw):
            continue
        if not line:
            if result:
                result.append('')
            continue
        if block:
            ending = line.find(block)
            result.append(line[:ending].strip().lstrip('*').strip() if ending >= 0
                          else line.lstrip('*').strip())
            if ending >= 0:
                if line[ending + len(block):].strip():
                    break
                block = None
            continue
        if opener and line.startswith(opener[0]):
            start, end = opener
            body = line[len(start):]
            if end in body:
                content, tail = body.split(end, 1)
                result.append(content.strip())
                if tail.strip():
                    break
            else:
                result.append(body.strip())
                block = end
            continue
        marker = next((mark for mark in markers if line.startswith(mark)), None)
        if marker is None:
            break
        result.append(line[len(marker):].strip())
    return result


def _consumer_rows(consumers: list[str]) -> list[str]:
    if len(set(consumers)) != len(consumers):
        raise ValueError('duplicate inbound consumer')
    if len(consumers) <= 100:
        return sorted(consumers)

    directories = {}
    for path in sorted(consumers):
        directory, slash, name = quote(path).rpartition('/')
        directories.setdefault('./' + directory + slash, []).append(name)

    rows = []
    for prefix, names in directories.items():
        for i, name in enumerate(names):
            group = prefix + '{' + name + '}'
            if len(group) > GROUP_WIDTH:
                raise ValueError('inbound path exceeds group width: ' + group)
            if i and len(rows[-1]) + 2 + len(name) <= GROUP_WIDTH:
                rows[-1] = rows[-1][:-1] + ', ' + name + '}'
            elif rows and len(rows[-1]) + 1 + len(group) <= GROUP_WIDTH:
                rows[-1] += ' ' + group
            else:
                rows.append(group)
    return rows


def tree(title: str, path: str, children: list[str]) -> list[str]:
    return [title, path] + ([f'{"└──" if i == len(children)-1 else "├──"} {child}'
                            for i, child in enumerate(children)] if children else ['└── none'])


def expected(path: str, node: dict, consumers: list[str]) -> list[str]:
    result = ['Purpose: ' + node['purpose'], 'Invariants: ' + node['invariants']]
    targets = [edge['target'] + (f" [{edge['usage']}]" if edge['target'].startswith('external: ')
                               else '') for edge in node['outbound']]
    result += tree('Outbound module/file tree:', path, sorted(targets))
    if node['reusable']:
        result += tree('Inbound consuming file tree:', path, _consumer_rows(consumers))
    return result


def verify(text: str, language: str, path: str, node: dict, consumers: list[str]) -> list[str]:
    actual = [line for line in first_comment(text, language) if line]
    try:
        start = next(i for i, line in enumerate(actual) if line.startswith('Purpose:'))
    except StopIteration:
        return [f'{path}: missing first-comment Purpose header']
    try:
        wanted = expected(path, node, consumers)
    except ValueError as exc:
        return [f'{path}: {exc}']
    if actual[start:start + len(wanted)] != wanted:
        return [f'{path}: stale purpose/invariants or direct dependency tree']
    extra = actual[:start] + actual[start + len(wanted):]
    if any(line.startswith(TREE_PREFIXES) for line in extra):
        return [f'{path}: unexpected extra tree entries']
    return []
