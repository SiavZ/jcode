# Purpose: Test the browser handoff benchmark offline.
# Invariants: No model, browser or daemon is used.
# Outbound module/file tree:
# scripts/browser_handoff_benchmark_checks.py
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: urllib [runtime]
# ├── scripts/browser_handoff_benchmark_daemon.py
# ├── scripts/browser_handoff_benchmark_metrics.py
# └── scripts/browser_handoff_benchmark_site.py
"""Offline self-test of the browser handoff benchmark."""

from __future__ import annotations

import json
from pathlib import Path

from browser_handoff_benchmark_site import Fixture, server_outcome, TASKS
from browser_handoff_benchmark_metrics import extract_trace, handoff_metrics, summarize, timing_fields
from browser_handoff_benchmark_daemon import environment


def self_test():
    from urllib.request import Request, urlopen
    from urllib.parse import urlencode
    from urllib.error import HTTPError
    trace = extract_trace('\n'.join(json.dumps(e) for e in [
        {'type': 'text_delta', 'text': 'I used handoff'},
        {'type': 'tool_start', 'id': 'x', 'name': 'browser'},
        {'type': 'tool_input', 'delta': '{"action":'},
        {'type': 'tool_input', 'delta': '"handoff"}'},
        {'type': 'tool_exec', 'id': 'x', 'name': 'browser'},
        {'type': 'tool_done', 'id': 'x', 'name': 'browser', 'error': None,
         'output': '{"decision_provider":"jcode","status":"done","action_trace":[{"status":"executed"}]}'}]))
    assert trace['browser_calls'][0]['action'] == 'handoff'
    assert trace['browser_calls'][0]['executed']
    assert trace['browser_calls'][0]['decision_provider'] == 'jcode'
    assert trace['browser_calls'][0]['handoff_status'] == 'done'
    assert trace['browser_calls'][0]['handoff_executed_steps'] == 1
    assert handoff_metrics(trace)['handoff_effective']
    call = trace['browser_calls'][0]
    for status, steps, error, effective in [('hand_back', 0, None, False),
                                            ('hand_back', 2, None, True),
                                            ('done', 0, None, True),
                                            ('done', 2, 'failed', False),
                                            (None, 0, None, False)]:
        sample = {'browser_calls': [dict(call, handoff_status=status, handoff_executed_steps=steps, error=error)]}
        assert handoff_metrics(sample)['handoff_effective'] == effective
    assert not extract_trace('{"type":"text_delta","text":"handoff"}')['browser_calls']
    assert environment(Path('/isolated-runtime'))['JCODE_DEBUG_CONTROL'] == '1'
    assert summarize([])['median_direct_over_handoff_ratio'] is None
    normal = {'pair': 1, 'mode': 'normal', 'valid_success': True,
              'handoff_used': True, 'handoff_effective': True, 'elapsed_seconds': 2}
    direct = {'pair': 1, 'mode': 'direct', 'valid_success': True,
              'handoff_used': False, 'elapsed_seconds': 3}
    assert summarize([normal, direct])['median_direct_over_handoff_ratio'] == 1.5
    assert summarize([normal, dict(direct, valid_success=False)])['eligible_speed_pairs'] == 0
    assert summarize([dict(normal, handoff_used=False), direct])['eligible_speed_pairs'] == 0
    assert summarize([dict(normal, handoff_effective=False), direct])['eligible_speed_pairs'] == 0
    assert environment(Path('/isolated-runtime'), 'direct')['JCODE_BROWSER_HANDOFF_DISABLED'] == '1'
    assert environment(Path('/isolated-runtime'), 'jev')['JCODE_BROWSER_HANDOFF_DISABLED'] == '0'
    assert timing_fields({'action_trace': [{'duration_ms': 12}], 'timing': {'total_ms': 40}}) == {
        'action_trace[0].duration_ms': 12, 'timing': {'total_ms': 40}}
    telemetry = extract_trace('\n'.join(json.dumps(e) for e in [
        {'type': 'tokens', 'input': 23, 'output': 4},
        {'type': 'done', 'text': 'receipt', 'usage': {'input_tokens': 23},
         'model_call_count': 2, 'actual_cost_usd': 0.001}]))
    assert telemetry['model_call_count'] == 2 and telemetry['actual_cost_usd'] == 0.001
    assert telemetry['usage_tokens'] == {'input_tokens': 23} and len(telemetry['token_events']) == 1
    assert extract_trace('')['model_call_count'] is None
    assert extract_trace('')['actual_cost_usd'] is None
    failed = summarize([normal, dict(direct, valid_success=False, timed_out=True, handoff_used=True,
                                    protocol_compliant=False)])
    assert failed['arms']['direct']['timeouts'] == 1 and failed['arms']['direct']['handoff_violations'] == 1
    assert failed['all_attempt_paired_ratios'] == [1.5] and failed['eligible_speed_pairs'] == 0
    target = [dict(r, pair=i, mode='jev' if r['mode'] == 'normal' else 'direct',
                   elapsed_seconds=1 if r['mode'] == 'normal' else 3)
              for i in range(3) for r in (normal, direct)]
    assert summarize(target)['target_met']
    assert not summarize(target)['full_suite_target_met']
    full = [dict(r, task=task, phase=phase) for task in TASKS
            for phase in ('discovery', 'heldout') for r in target]
    assert summarize(full)['full_suite_target_met']
    assert not summarize(target[:4])['target_met']
    assert not summarize([dict(r, valid_success=False) if r['mode'] == 'jev' else r for r in target])['target_met']
    fixture = Fixture()
    try:
        token, url = fixture.add()
        assert not fixture.state(token)['receipt_page_served']
        root = url.rsplit('/', 1)[0]
        for step in ('start', 'guides', 'browser', 'navigation'):
            with urlopen(root + '/' + step) as response:
                assert response.status == 200
        with urlopen(root + '/receipt') as response:
            assert fixture.state(token)['receipt'].encode() in response.read()
        assert fixture.state(token)['receipt_page_served']
        assert not fixture.state(token)['confirmation_dom_observed']
        with urlopen(Request(root + '/visible', data=b'')) as response:
            assert response.status == 200
        assert fixture.state(token)['confirmation_dom_observed']
        with urlopen(Request(root + '/left', data=b'')) as response:
            assert response.status == 200
        assert not fixture.state(token)['confirmation_dom_observed']
        assert server_outcome(fixture.state(token))
        # Exercise all task variants, required route order, bad fields, and hidden receipts.
        for phase in ('discovery', 'heldout'):
            for task in TASKS:
                token, url = fixture.add(task, phase)
                root = url.rsplit('/', 1)[0]
                values = TASKS[task][phase]
                def get(step):
                    with urlopen(root + '/' + step) as response:
                        return response.read().decode()
                def post(step, fields):
                    with urlopen(Request(root + '/' + step, data=urlencode(fields).encode())) as response:
                        return response.read().decode()
                if task != 'navigation':
                    try:
                        get('receipt')
                        raise AssertionError('Premature receipt served')
                    except HTTPError as exc:
                        assert exc.code == 404
                get('start')
                if task == 'navigation':
                    assert values[0] in get('guides')
                    assert values[1] in get('browser')
                    get('navigation')
                elif task == 'search':
                    assert 'No matching results' in get('results?q=wrong&category=all')
                    assert not fixture.state(token)['search_valid']
                    get('results?' + urlencode({'q': values[0], 'category': values[1]}))
                    get('item')
                    get('navigation')
                else:
                    get('request')
                    fields = dict(zip(('name', 'email', 'notes'), values))
                    assert 'Invalid' in post('submit', fields)
                    assert not fixture.state(token)['form_valid']
                    fields.update(delivery='pickup', confirm='yes')
                    assert 'View navigation receipt' in post('submit', fields)
                get('receipt')
                state = fixture.state(token)
                assert server_outcome(state)
                assert not server_outcome(dict(state, requests=[]))
                assert not state['confirmation_dom_observed']
                post('visible', {})
                assert fixture.state(token)['confirmation_dom_observed']
    finally:
        fixture.close()
    print(json.dumps({'type': 'self_test', 'passed': True, 'live_browser_or_jcode_launched': False}))
