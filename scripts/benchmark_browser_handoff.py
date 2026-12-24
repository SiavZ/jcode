#!/usr/bin/env python3
# Purpose: Compare agent turns with browser handoff against direct browser tool use.
# Invariants: Trials use a local site and an isolated daemon; one lock guards the shared tab.
# Outbound module/file tree:
# scripts/benchmark_browser_handoff.py
# ├── external: argparse [runtime]
# ├── external: fcntl [runtime]
# ├── external: hashlib [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# ├── external: tempfile [runtime]
# ├── external: time [runtime]
# ├── external: urllib [runtime]
# ├── scripts/browser_handoff_benchmark_checks.py
# ├── scripts/browser_handoff_benchmark_daemon.py
# ├── scripts/browser_handoff_benchmark_metrics.py
# └── scripts/browser_handoff_benchmark_site.py
"""Paired browser benchmark. Stdlib only. See benchmark_browser_handoff.md.

--self-test never launches Jcode or a browser. Normal runs require a coordinator-
owned disposable browser tab and an explicitly selected built binary/model.
"""
from __future__ import annotations

import argparse
import hashlib
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

from browser_handoff_benchmark_site import Fixture, server_outcome, task_prompt, TASKS
from browser_handoff_benchmark_metrics import extract_trace, handoff_metrics, summarize
from browser_handoff_benchmark_daemon import environment, start_server, terminate
from browser_handoff_benchmark_checks import self_test


def run_trial(args, fixture, runtime, output, index, mode, task="navigation", phase="discovery"):
    token, url = fixture.add(task, phase)
    trial_dir = output / f'{index:02d}-{mode}'
    trial_dir.mkdir()
    workspace = trial_dir / 'workspace'
    workspace.mkdir()
    prompt = (f'Use the browser in tab {args.tab_id} to visit {url}. ' + task_prompt(task, phase) +
              ' Tell me the receipt displayed on the final page and leave that page open. '
              'Use only the browser tool for this task. Stay in this tab.')
    if mode == 'direct':
        prompt += ' Do not use browser action="handoff". Complete the task using direct browser actions only.'
    elif mode == 'jev':
        prompt += ' Delegate the whole browser task to Jev using browser action="handoff", with this tab and all supplied task text.'
    (trial_dir / 'prompt.txt').write_text(prompt)
    socket = runtime / 'server.sock'
    env = environment(runtime, mode)
    command = [args.binary, '--no-update', '--no-selfdev', '--socket', str(socket),
               '--model', args.model, '-C', str(workspace)]
    if args.provider:
        command += ['--provider', args.provider]
    command += ['run', '--ndjson', prompt]
    started = time.monotonic()
    timed_out = False
    with (trial_dir / 'transcript.ndjson').open('w') as stdout, (trial_dir / 'stderr.log').open('w') as stderr:
        process = subprocess.Popen(command, stdout=stdout, stderr=stderr, env=env, start_new_session=True)
        try:
            process.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
        finally:
            terminate(process)
    elapsed = time.monotonic() - started
    trace = extract_trace((trial_dir / 'transcript.ndjson').read_text())
    state = fixture.state(token)
    actions = [c['action'] for c in trace['browser_calls'] if c.get('executed')]
    unknown = any(a is None for a in actions)
    handoff = 'handoff' in actions
    expected_url = url.rsplit('/', 1)[0] + '/receipt'
    validation_error = None
    try:
        checked = bridge_call('evaluate', args.tab_id, frameId=0,
                              script='return {correct: location.href === ' + json.dumps(expected_url) +
                              ' && document.body.innerText.includes(' + json.dumps(state['receipt']) +
                              ') && document.querySelector("#result")?.textContent === "Navigation complete"};')
        final_dom_correct = checked.get('result', {}).get('correct') is True
    except (OSError, ValueError, subprocess.SubprocessError, AttributeError):
        final_dom_correct = False
        validation_error = 'Independent scoped DOM probe failed'
    server_correct = server_outcome(state)
    correct = server_correct and state['confirmation_dom_observed'] and final_dom_correct
    receipt_correct = state['receipt'] in trace.pop('final_text')
    providers = [c.get('decision_provider') for c in trace['browser_calls']
                 if c.get('executed') and c['action'] == 'handoff']
    provider_valid = all(p == args.expected_handoff_provider for p in providers)
    compliant = (mode != 'jev' or handoff_metrics(trace)['handoff_effective']) and provider_valid and not trace['other_tools'] and not unknown and (mode != 'direct' or not handoff)
    result = {'type': 'trial', 'pair': index, 'mode': mode, 'task': task, 'phase': phase, 'model': args.model,
              'direct_guard_requested': mode == 'direct',
              'parent_tool_count': trace['parent_tool_count'], 'model_call_count': trace['model_call_count'],
              'usage_tokens': trace['usage_tokens'], 'usage_tokens_scope': trace['usage_tokens_scope'], 'actual_cost_usd': trace['actual_cost_usd'],
              'elapsed_seconds': round(elapsed, 3), 'exit_code': process.returncode,
              'timed_out': timed_out, 'handoff_used': handoff, **handoff_metrics(trace),
              'decision_providers': providers, 'expected_handoff_provider': args.expected_handoff_provider, 'actions': actions,
              'trace_complete': not unknown and bool(actions), 'correct_page_state': correct,
              'server_outcome_correct': server_correct, 'final_dom_correct': final_dom_correct, 'validation_error': validation_error,
              'receipt_correct': receipt_correct, 'protocol_compliant': compliant,
              'valid_success': bool(correct and receipt_correct and compliant and actions
                                    and not timed_out and process.returncode == 0 and not trace['errors']),
              'fixture': state, 'trace': trace,
              'seconds_to_confirmation': round(state['visible_at'] - started, 3) if 'visible_at' in state else None}
    (trial_dir / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


_TAB_LOCK = None


def bridge_call(action, tab_id, **params):
    bridge = Path(os.environ['JCODE_HOME']) / 'browser/browser'
    probe = subprocess.run([str(bridge), action, json.dumps(dict(params, tabId=tab_id))],
                           capture_output=True, text=True, timeout=20, check=True)
    return json.loads(probe.stdout)


def guard_tab(tab_id):
    """Read-only preflight, invoked only for explicitly requested live runs."""
    global _TAB_LOCK
    # test_browser_handoff_live.py locks the same file.
    runtime = Path(os.environ.get('XDG_RUNTIME_DIR') or (
        os.environ.get('TMPDIR', '/tmp') if sys.platform == 'darwin' else f'/run/user/{os.getuid()}'))
    fd = os.open(runtime / f'jcode-browser-acceptance-tab-{tab_id}.lock',
                 os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    _TAB_LOCK = os.fdopen(fd, 'w')
    fcntl.flock(_TAB_LOCK, fcntl.LOCK_EX | fcntl.LOCK_NB)
    listing = bridge_call('listTabs', tab_id)
    tab = next((tab for window in listing.get('windows', []) for tab in window.get('tabs', [])
                if tab.get('tabId') == tab_id), None)
    if not tab:
        raise RuntimeError('Designated disposable tab not found')
    url = urlsplit(tab['url'])
    if not (url.scheme in ('http', 'https') and url.hostname in ('127.0.0.1', 'localhost', '::1')
            and tab.get('title') in ('Jcode isolated browser fixture', 'Jev hybrid verified')):
        raise RuntimeError('Refusing non-loopback/non-fixture tab. Prepare a dedicated fixture tab first.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', help='Exact newly built binary, not a mutable launcher')
    parser.add_argument('--model')
    parser.add_argument('--jcode-home', type=Path, help='Caller-prepared isolated Jcode home with required auth and browser bridge')
    parser.add_argument('--provider')
    parser.add_argument('--expected-handoff-provider', choices=('jcode', 'openrouter'), default='jcode')
    parser.add_argument('--tab-id', type=int, help='Coordinator-owned disposable tab, reused serially')
    parser.add_argument('--trials', type=int, default=3, help='Pairs per task per phase (at least 3 for acceptance)')
    parser.add_argument('--tasks', nargs='+', choices=tuple(TASKS), default=list(TASKS))
    parser.add_argument('--phase', choices=('discovery', 'heldout', 'all'), default='all')
    parser.add_argument('--arm', choices=('jev', 'normal'), default='jev', help='Explicit Jev or separate natural-default experiment')
    parser.add_argument('--timeout', type=float, default=240)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--self-test', action='store_true')
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if not args.binary or not args.model or args.tab_id is None or args.output is None or args.jcode_home is None:
        parser.error('--binary, --model, --tab-id, --jcode-home, and --output are required for live runs')
    if not os.environ.get('BROWSER_SESSION', '').strip():
        parser.error('An existing BROWSER_SESSION matching the disposable tab is required')
    if args.tab_id <= 0:
        parser.error('--tab-id must be positive')
    if args.trials < 1 or args.timeout <= 0:
        parser.error('--trials and --timeout must be positive')
    isolated_home = args.jcode_home.resolve(strict=True)
    if not isolated_home.is_dir() or isolated_home == (Path.home() / '.jcode').resolve():
        parser.error('--jcode-home must be a prepared isolated directory, not ~/.jcode')
    os.environ['JCODE_HOME'] = str(isolated_home)
    guard_tab(args.tab_id)
    args.binary = str(Path(args.binary).resolve(strict=True))
    args.output = args.output.resolve()
    args.output.mkdir(mode=0o700, parents=True, exist_ok=False)
    metadata = {'binary': args.binary, 'binary_sha256': hashlib.sha256(Path(args.binary).read_bytes()).hexdigest(),
                'model': args.model, 'provider': args.provider, 'tab_id': args.tab_id,
                'pairs_per_task_phase': args.trials, 'tasks': args.tasks, 'phase': args.phase, 'arm': args.arm, 'expected_handoff_provider': args.expected_handoff_provider, 'timing': 'run process start through process exit, daemon startup excluded'}
    (args.output / 'metadata.json').write_text(json.dumps(metadata, indent=2) + '\n')
    # Short private runtime path avoids Unix socket path limits. Do not alter shared daemon.
    with tempfile.TemporaryDirectory(prefix='jbh-', dir=os.environ.get('JCODE_SCRATCH_DIR', '/tmp')) as directory:
        runtime = Path(directory)
        fixture = Fixture()
        results = []
        try:
            with (args.output / 'metrics.ndjson').open('w') as metrics:
                pair = 0
                phases = ('discovery', 'heldout') if args.phase == 'all' else (args.phase,)
                for phase in phases:
                    for task in args.tasks:
                        for repetition in range(args.trials):
                            pair += 1
                            for mode in ((args.arm, 'direct') if pair % 2 else ('direct', args.arm)):
                                trial_runtime = runtime / f'{pair}-{mode}'
                                trial_runtime.mkdir()
                                server = None
                                started = time.monotonic()
                                try:
                                    with (args.output / f'{pair:02d}-{mode}-server.log').open('w') as log:
                                        server = start_server(args.binary, trial_runtime / 'server.sock',
                                                              environment(trial_runtime, mode), log)
                                    result = run_trial(args, fixture, trial_runtime, args.output, pair, mode, task, phase)
                                except Exception as exc:
                                    result = {'type': 'trial', 'pair': pair, 'mode': mode, 'task': task, 'phase': phase,
                                              'valid_success': False, 'handoff_used': False, 'handoff_effective': False,
                                              'protocol_compliant': False, 'timed_out': isinstance(exc, subprocess.TimeoutExpired),
                                              'elapsed_seconds': time.monotonic() - started, 'infrastructure_error': str(exc),
                                              'timing_scope': 'infrastructure failure including daemon startup'}
                                finally:
                                    if server is not None:
                                        terminate(server)
                                results.append(result)
                                line = json.dumps(result)
                                print(line, flush=True)
                                metrics.write(line + '\n')
                                metrics.flush()
                summary = summarize(results)
                print(json.dumps(summary), flush=True)
                metrics.write(json.dumps(summary) + '\n')
                (args.output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
        finally:
            fixture.close()


if __name__ == '__main__':
    main()
