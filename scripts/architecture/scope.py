# Purpose: Select changed tracked files while retaining global architecture failures.
# Invariants: Git revisions resolve before diffing; scopes never erase release evidence.
# Outbound module/file tree:
# scripts/architecture/scope.py
# ├── external: json [runtime]
# ├── external: subprocess [runtime]
# ├── scripts/architecture/headers.py
# └── scripts/architecture/physical_lines.py
# Inbound consuming file tree:
# scripts/architecture/scope.py
# ├── scripts/architecture/check.py
# └── scripts/test_architecture.py
import json
import subprocess

from .headers import first_comment
from .physical_lines import physical_lines

# Ratchet: added files must meet these two rules; ledger rows are regenerated only by root.
NEW_FILE_RULES = ('missing first-comment Purpose header', '>500 physical lines without reviewed extraction decision')
LEDGER_ROWS = ('inventory ledger row', 'stale row for removed path')
UPSTREAM_BASELINE = 'architecture/upstream-baseline.json'


def changed_paths(root, base, tracked, diff_filter='ACMRTUXB'):
    try:
        return _changed_paths(root, base, tracked, diff_filter)
    except subprocess.CalledProcessError as exc:
        raise ValueError('cannot resolve or diff changed-from commit') from exc


def _changed_paths(root, base, tracked, diff_filter):
    resolved = subprocess.run(['git', 'rev-parse', '--verify', base + '^{commit}'],
                              cwd=root, check=True, stdout=subprocess.PIPE).stdout.decode().strip()
    # Explicit rename detection keeps a moved legacy file out of the added set.
    result = subprocess.run(['git', 'diff', '--name-only', '-z', '--find-renames', '--diff-filter=' + diff_filter,
                             resolved, '--'], cwd=root, check=True, stdout=subprocess.PIPE)
    changed = set(result.stdout.decode('utf-8', 'surrogateescape').split('\0')) - {''}
    return sorted(changed & set(tracked)), resolved


def apply(report, selected, global_errors):
    selected = set(selected)
    known = {r['path'] for r in report['files']}
    release = list(report['errors'])
    errors = set(global_errors)
    errors.update(e for e in release if e.split(': ', 1)[0] in selected)
    errors.update(p + ': requested path is not tracked' for p in selected - known)
    # Reject cycles touching scope even when a legacy report-only policy is used.
    for component in report['graph']['cycles']:
        if selected.intersection(component):
            errors.add('dependency cycle: ' + ', '.join(component))
    report['release_errors'] = release
    report['errors'] = sorted(errors)
    report['summary']['scope_errors'] = len(errors)
    report['scope'] = sorted(selected)
    return report


def inherited_debt(root, report, candidates):
    """Header and size findings whose path already carries that debt in the merged upstream baseline commit."""
    baseline = root / UPSTREAM_BASELINE
    if not baseline.exists():
        return set()
    pin = json.loads(baseline.read_text(encoding='utf-8'))
    if not isinstance(pin, dict) or pin.get('version') != 1 or not isinstance(pin.get('commit'), str):
        raise ValueError(f'{UPSTREAM_BASELINE}: expected a version 1 commit pin')
    commit = pin['commit']
    # A branch name, HEAD or an unrelated object must never authorize its own findings.
    merges = subprocess.run(['git', 'rev-list', '--merges', '--parents', 'HEAD'], cwd=root, stdout=subprocess.PIPE)
    if merges.returncode or not any(commit in row.split()[2:] for row in merges.stdout.decode().splitlines()):
        raise ValueError(f'{UPSTREAM_BASELINE}: expected a merged side parent (fetch full history)')
    languages = {r['path']: r['language'] for r in report['files'] if r['path'] in candidates}
    debt = set()
    for error in report['errors']:
        path, _, rule = error.partition(': ')
        if rule not in NEW_FILE_RULES or path not in languages:
            continue
        shown = subprocess.run(['git', 'cat-file', 'blob', f'{commit}:{path}'], cwd=root,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        if shown.returncode:
            continue  # Absent upstream: the fork authored this file, so its debt is new.
        if rule == NEW_FILE_RULES[1] and physical_lines(shown.stdout) > 500:
            debt.add(error)
        elif rule == NEW_FILE_RULES[0] and not any(line.startswith('Purpose:') for line in first_comment(
                shown.stdout.decode('utf-8', 'replace'), languages[path])):
            debt.add(error)
    return debt


def ratchet(root, report, added, governed):
    """Fail only new debt: governed paths keep every rule, added paths the header and size rules."""
    global_errors, selected = set(report['global_errors']), set(report['scope'])

    inherited = inherited_debt(root, report, set(added) - governed)

    def kept(error):
        if any(row in error for row in LEDGER_ROWS):
            return False
        path = error.split(': ', 1)[0]
        if error in global_errors or path in governed or path not in selected:
            return True
        # Modified ungoverned legacy paths carry no header or record debt; added ones skip the upstream baseline's.
        return path in added and error not in inherited and any(rule in error for rule in NEW_FILE_RULES)
    report['errors'] = [e for e in report['errors'] if kept(e)]
    report['summary']['scope_errors'] = len(report['errors'])
    report['ratchet'] = {'added': sorted(selected.intersection(added)),
                         'governed': sorted(selected.intersection(governed)),
                         'inherited': sorted(inherited)}
    return report
