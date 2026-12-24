# Purpose: Hold the fake GitHub CLI and the CI jobs it reports for the release script tests.
# Invariants: The fake CLI answers from a local file and rejects unknown calls.
# Outbound module/file tree:
# scripts/quick_release_fixture.py
# └── external: python [runtime]
"""The fake GitHub CLI and the CI jobs it reports for the release script tests."""

MANDATORY_JOBS = (
    "Build & Test (ubuntu-latest)",
    "Build & Test (macos-latest)",
    "Build & Test (windows-latest)",
    "Windows ARM64 Release Configuration",
    "Linux Release Build",
)
FAKE_GH = r'''#!/usr/bin/env python3
import json
import os
from pathlib import Path
import subprocess
import sys

args = sys.argv[1:]
config = json.loads(Path(os.environ["TEST_CI_CONFIG"]).read_text())
scenario = config["scenario"]
with open(os.environ["TEST_GH_LOG"], "a") as log:
    log.write(json.dumps(args) + "\n")
dispatched = Path(os.environ['TEST_CI_CONFIG']).with_suffix('.requested')
if args[:2] == ['workflow', 'run']:
    assert args == ['workflow', 'run', 'ci.yml', '--repo', '1jehuang/jcode', '--ref', 'master']
    assert scenario in ('need_ci', 'moving_head', 'dispatch_error', 'dispatched_red')
    assert not dispatched.exists()
    if scenario == 'dispatch_error':
        sys.exit(1)
    dispatched.touch()
    sys.exit(0)
if args[:2] == ["repo", "view"]:
    if scenario == "repo_error":
        sys.exit(1)
    print(config.get("repository", "owner/repo"))
    sys.exit(0)
if args[:2] == ["run", "view"]:
    assert args[2] == '234' and os.environ['GH_REPO'] == '1jehuang/jcode'
    print('completed failure' if scenario == 'release_failed' else 'completed success')
    sys.exit(0)
if args[0] == "release":
    if args[1] == "view" and "--json" in args:
        print("false" if scenario == "public_release" else "true")
    sys.exit(0)
if args[0] != "api":
    sys.exit("Unexpected gh command: " + repr(args))
if scenario == "api_error":
    sys.exit(1)
endpoint = args[1]
if endpoint.endswith('/releases/latest'):
    print(json.dumps({'tag_name': 'v1.2.2', 'draft': False, 'prerelease': False}))
    sys.exit(0)
if endpoint.endswith('/releases?per_page=100'):
    print(json.dumps([[{'tag_name': 'v1.2.3'}]] if scenario == 'reserved_draft' else [[]]))
    sys.exit(0)
if endpoint.endswith('/git/ref/heads/master'):
    moved = scenario == 'old_head' or (scenario == 'moving_head' and dispatched.exists())
    print(json.dumps({'object': {'sha': 'b' * 40 if moved else config['sha']}}))
    sys.exit(0)
run = dict(id=100, run_number=10, run_attempt=1, head_sha=config["sha"],
           event="push", head_branch="master", path=".github/workflows/ci.yml",
           status="completed", conclusion="success")
if dispatched.exists() and ('/workflows/ci.yml/' in endpoint or '/runs/100' in endpoint):
    run.update(event='workflow_dispatch', head_repository={'full_name': '1jehuang/jcode'})
    if scenario == 'dispatched_red':
        run['conclusion'] = 'failure'
if scenario == "failure":
    run["conclusion"] = "failure"
elif scenario == "pending":
    run.update(status="in_progress", conclusion=None)
elif scenario == "other_sha":
    run["head_sha"] = "b" * 40
elif scenario == "pull_request":
    run["event"] = "pull_request"
if '/workflows/release.yml/runs?branch=' in endpoint:
    assert 'branch=v1.2.3&event=push' in endpoint
    print(json.dumps([{'workflow_runs': [run] if scenario == 'deleted_tag' else []}]))
elif "/workflows/release.yml/runs?" in endpoint:
    assert f'head_sha={config["sha"]}&event=push' in endpoint
    run.update(id=234, path='.github/workflows/release.yml', head_branch='v1.2.3')
    print(json.dumps([{'workflow_runs': [run]}]))
elif endpoint.endswith('/runs/234'):
    run.update(id=234, path='.github/workflows/release.yml', head_branch='v1.2.3')
    if scenario == 'attempt_changed' and Path(os.environ['DOWNLOADED']).exists():
        run.update(run_attempt=2)
    print(json.dumps(run))
elif '/runs/234/attempts/1/jobs?' in endpoint:
    def job(name, *steps):
        return dict(name=name, status='completed', conclusion='success', run_id=234,
                    head_sha=config['sha'], run_attempt=1,
                    steps=[dict(name=s, conclusion='success') for s in steps])
    final = job('Finalize release', 'Verify staged assets before publication',
                'Publish completed release', 'Verify public assets and exact source provenance',
                'Smoke test public Linux installer in an isolated home')
    mac = [job(f'Build ({arch}-apple-darwin)', 'Package binary', 'Publish asset to release')
           for arch in ('x86_64', 'aarch64')]
    win = job('Sign and publish Windows assets', 'Determine signing mode',
              'Authenticode-sign Windows binaries', 'Verify signatures and package Windows assets',
              'Publish Windows assets to release')
    if scenario == 'no_smoke':
        final['steps'][-1]['conclusion'] = 'skipped'
    if scenario == 'wrong_attempt':
        final['run_attempt'] = 2
    if scenario == 'no_package':
        mac[0]['steps'][0]['conclusion'] = 'skipped'
    if scenario in ('undisclosed', 'unsigned'):
        win['steps'][1]['conclusion'] = 'skipped'
    print(json.dumps([{'jobs': [final, win, *mac]}]))
elif endpoint.endswith('/releases/tags/v1.2.3'):
    print(json.dumps({'body': 'Windows executables are **unsigned**. WINDOWS_SIGNING_REQUIRED=false'
                      if scenario == 'unsigned' else ''}))
elif "/workflows/ci.yml/runs?" in endpoint:
    missing = scenario in ('missing', 'need_ci', 'old_head', 'moving_head', 'dispatch_error', 'dispatched_red')
    if scenario == 'delayed_index':
        missing = 'head_sha=' in endpoint
        run.update(event='workflow_dispatch', head_repository={'full_name': '1jehuang/jcode'},
                   status='queued', conclusion=None)
    page = {"workflow_runs": [] if missing and not dispatched.exists() else [run]}
    assert ('--paginate' in args) == ('head_sha=' in endpoint)
    print(json.dumps([page] if '--paginate' in args else page))
elif "/jobs?" in endpoint:
    jobs = [dict(name=name, status="completed", conclusion="success")
            for name in config["jobs"]]
    if scenario == "missing_job":
        jobs.pop()
    elif scenario == "failed_job":
        jobs[-1]["conclusion"] = "failure"
    print(json.dumps([{"jobs": jobs}]))
else:
    marker = Path(os.environ["TEST_CONFIRMATION_MARKER"])
    if marker.exists():
        if scenario == "head_changed":
            subprocess.run(["git", "commit", "--allow-empty", "-m", "Concurrent change"],
                           check=True, stdout=subprocess.DEVNULL)
        elif scenario == "local_tag_changed":
            subprocess.run(["git", "tag", "-f", "v1.2.3", "HEAD^"],
                           check=True, stdout=subprocess.DEVNULL)
        elif scenario == "rerun":
            run["run_attempt"] = 2
        elif scenario == "dirty_during_ci":
            with open("Cargo.toml", "a") as manifest:
                manifest.write("# Concurrent source change\n")
    marker.touch()
    print(json.dumps(run))
'''
