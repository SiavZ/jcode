# Purpose: Read benchmark transcripts and compare the handoff arm with the direct arm.
# Invariants: Failed trials are counted and never dropped from the comparison.
# Outbound module/file tree:
# scripts/browser_handoff_benchmark_metrics.py
# ├── external: json [runtime]
# ├── external: statistics [runtime]
# └── scripts/browser_handoff_benchmark_site.py
"""Read benchmark transcripts and compare the handoff arm with the direct arm."""

from __future__ import annotations

import json
import statistics

from browser_handoff_benchmark_site import TASKS


def extract_trace(text):
    """Use actual tool input/exec/done events, never assistant prose mentions."""
    calls, current, final, errors = {}, None, '', []
    telemetry = {'model_call_count': None, 'usage_tokens': None, 'usage_tokens_scope': 'last reported snapshot, not task total', 'actual_cost_usd': None, 'token_events': []}
    for line in text.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if not isinstance(event, dict):
            continue
        kind = event.get('type')
        if kind == 'tokens':
            telemetry['token_events'].append(event)
        elif kind == 'done':
            final = event.get('text', final)
            telemetry['usage_tokens'] = event.get('usage')
            telemetry['model_call_count'] = event.get('model_call_count')
            telemetry['actual_cost_usd'] = event.get('actual_cost_usd')
        elif kind == 'tool_start':
            current = event['id']
            calls[current] = {'id': current, 'name': event['name'], 'input_text': '', 'executed': False}
        elif kind == 'tool_input' and current in calls:
            calls[current]['input_text'] += event.get('delta', '')
        elif kind in ('tool_exec', 'tool_done'):
            call = calls.setdefault(event['id'], {'id': event['id'], 'name': event['name'], 'input_text': ''})
            call['executed'] = True
            if kind == 'tool_done':
                call['error'] = event.get('error')
                try:
                    output = json.loads(event.get('output', '{}'))
                    call['decision_provider'] = output.get('decision_provider') if isinstance(output, dict) else None
                    if isinstance(output, dict):
                        call['handoff_status'] = output.get('status')
                        call['timing_instrumentation'] = timing_fields(output)
                        steps = output.get('action_trace', [])
                        call['handoff_executed_steps'] = sum(
                            isinstance(step, dict) and step.get('status') == 'executed'
                            for step in steps) if isinstance(steps, list) else 0
                except (ValueError, TypeError):
                    call['decision_provider'] = None
        elif kind == 'text_delta':
            final += event.get('text', '')
        elif kind == 'text_replace':
            final = event.get('text', '')
        elif kind == 'error':
            errors.append(event)
    browser = []
    other = []
    for call in calls.values():
        try:
            value = json.loads(call.pop('input_text'))
        except (ValueError, TypeError):
            value = {}
        if call['name'].split('.')[-1] == 'browser':
            call['action'] = value.get('action') if isinstance(value, dict) else None
            browser.append(call)
        elif call.get('executed'):
            other.append(call['name'])
    return {'browser_calls': browser, 'other_tools': other, 'final_text': final, 'errors': errors,
            'parent_tool_count': sum(bool(c.get('executed')) for c in calls.values()), **telemetry}


def timing_fields(value, path=''):
    """Keep instrumented timings with paths/units intact, never infer missing spans."""
    found = {}
    if isinstance(value, dict):
        for key, child in value.items():
            child_path = f'{path}.{key}' if path else key
            if any(word in key.lower() for word in ('timing', 'elapsed', 'duration', 'latency')):
                found[child_path] = child
            else:
                found.update(timing_fields(child, child_path))
    elif isinstance(value, list):
        for index, child in enumerate(value):
            found.update(timing_fields(child, f'{path}[{index}]'))
    return found


def handoff_metrics(trace):
    calls = [call for call in trace['browser_calls']
             if call.get('executed') and call.get('action') == 'handoff']
    effective = [call for call in calls if not call.get('error') and
                 (call.get('handoff_status') == 'done' or call.get('handoff_executed_steps', 0) > 0)]
    return {'handoff_effective': bool(effective),
            'handoff_done_calls': sum(call.get('handoff_status') == 'done' and not call.get('error')
                                      for call in calls),
            'handoff_executed_steps': sum(call.get('handoff_executed_steps', 0) for call in calls),
            'handoff_statuses': [call.get('handoff_status') for call in calls]}


def summarize(results):
    pairs = {}
    for r in results:
        pairs.setdefault((r.get('phase', 'discovery'), r.get('task', 'navigation'), r['pair']), {})[r['mode']] = r
    comparison = 'jev' if any(r['mode'] == 'jev' for r in results) else 'normal'
    complete = [p for p in pairs.values() if comparison in p and 'direct' in p]
    eligible = [p for p in complete if all(p[m]['valid_success'] for m in (comparison, 'direct'))
                and p[comparison]['handoff_used'] and p[comparison].get('handoff_effective', False)
                and not p['direct']['handoff_used']]
    ratios = [p['direct']['elapsed_seconds'] / p[comparison]['elapsed_seconds'] for p in eligible]
    all_ratios = [p['direct']['elapsed_seconds'] / p[comparison]['elapsed_seconds'] for p in complete
                  if p[comparison]['elapsed_seconds'] > 0]
    arms = {}
    for mode in (comparison, 'direct'):
        rows = [r for r in results if r['mode'] == mode]
        times = [r['elapsed_seconds'] for r in rows]
        arms[mode] = {'attempts': len(rows), 'successes': sum(r['valid_success'] for r in rows),
                      'success_rate': sum(r['valid_success'] for r in rows) / len(rows) if rows else None,
                      'failures': sum(not r['valid_success'] for r in rows),
                      'timeouts': sum(r.get('timed_out', False) for r in rows),
                      'protocol_violations': sum(not r.get('protocol_compliant', True) for r in rows),
                      'handoff_violations': sum(r['handoff_used'] for r in rows) if mode == 'direct' else 0,
                      'all_attempt_seconds': times, 'median_all_attempt_seconds': statistics.median(times) if times else None}
    ratio = statistics.median(ratios) if ratios else None
    summary = {'type': 'summary', 'comparison_arm': comparison, 'trials': len(results), 'arms': arms,
               'eligible_speed_pairs': len(eligible), 'valid_successes': {m: a['successes'] for m, a in arms.items()},
               'normal_handoff_rate': sum(r['handoff_used'] for r in results if r['mode'] == 'normal') /
                    max(1, sum(r['mode'] == 'normal' for r in results)),
               'paired_direct_over_handoff_ratios': ratios, 'median_direct_over_handoff_ratio': ratio,
               'all_attempt_paired_ratios': all_ratios,
               'median_all_attempt_paired_ratio': statistics.median(all_ratios) if all_ratios else None,
               'target_met': bool(comparison == 'jev' and len(complete) >= 3 and len(eligible) >= 3 and ratio is not None and ratio >= 2 and all_ratios and statistics.median(all_ratios) >= 2
                                  and arms[comparison]['successes'] >= arms['direct']['successes']),
               'note': 'Success-only ratios exclude failures, which remain in all-attempt timing and counts. '
                       'Timeout timings are censored. No inferred model calls, token totals, or prices.'}
    groups = {(r.get('phase', 'discovery'), r.get('task', 'navigation')) for r in results}
    if len(groups) > 1:
        summary['by_phase_task'] = {f'{phase}/{task}': summarize([r for r in results
            if r.get('phase', 'discovery') == phase and r.get('task', 'navigation') == task])
            for phase, task in sorted(groups)}
        summary['target_met'] = all(g['target_met'] for g in summary['by_phase_task'].values())
    summary['full_suite_target_met'] = bool(summary['target_met'] and groups == {
        (phase, task) for phase in ('discovery', 'heldout') for task in TASKS})
    return summary
