# Purpose: Serve the local website that the browser handoff benchmark asks agents to use.
# Invariants: The site binds to loopback and holds no real data.
# Outbound module/file tree:
# scripts/browser_handoff_benchmark_site.py
# ├── external: http [runtime]
# ├── external: json [runtime]
# ├── external: secrets [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# └── external: urllib [runtime]
"""The local website the browser handoff benchmark asks agents to use."""

from __future__ import annotations

import json
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

TASKS = {
    'navigation': {'discovery': ('Browser guide', 'Navigation examples'),
                   'heldout': ('Storage guide', 'Backup examples')},
    'search': {'discovery': ('cedar', 'tools'), 'heldout': ('maple', 'supplies')},
    'form': {'discovery': ('Alex Example', 'alex@example.invalid', 'Please reserve the blue sample.'),
             'heldout': ('Robin Sample', 'robin@example.invalid', 'Please reserve the green sample.')},
}


def task_prompt(task, phase):
    values = TASKS[task][phase]
    if task == 'navigation':
        return f'Navigate through Browse guides to {values[0]}, then {values[1]}, then View navigation receipt.'
    if task == 'search':
        return (f'Search the catalog for {values[0]}, filter Category to {values[1]}, submit Search, '
                'open the matching item, then Specifications, then View navigation receipt.')
    return (f'Open Sample request. Fill Name with {values[0]!r}, Email with {values[1]!r}, '
            f'and Notes with {values[2]!r}. Select Delivery as pickup, check I confirm, '
            'then submit Request sample and open View navigation receipt. This is a synthetic localhost form with no external writes.')


class Fixture:
    def __init__(self):
        self.trials = {}
        self.lock = threading.Lock()
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                self.handle_request(False)

            def do_POST(self):
                self.handle_request(True)

            def handle_request(self, post):
                parts = urlsplit(self.path).path.strip('/').split('/')
                if len(parts) != 2:
                    self.send_error(404)
                    return
                token, step = parts
                with fixture.lock:
                    state = fixture.trials.get(token)
                    if state is None:
                        self.send_error(404)
                        return
                    query = parse_qs(urlsplit(self.path).query)
                    if post:
                        query = parse_qs(self.rfile.read(int(self.headers.get('Content-Length', '0'))).decode())
                    state['requests'].append({'step': step, 'method': self.command, 'fields': query})
                    root = '/' + token
                    body = None
                    pages = {
                        'start': ('Jcode documentation', 'guides', 'Browse guides'),
                        'guides': ('Guides', 'browser', state['values'][0]),
                        'browser': (state['values'][0], 'navigation', state['values'][1]),
                        'navigation': ('Navigation examples', 'receipt', 'View navigation receipt'),
                    }
                    if not post and state['task'] == 'search' and step == 'start':
                        body = f'''<h1>Catalog</h1><form action="{root}/results">
<label>Search catalog <input name="q"></label><label>Category <select name="category">
<option>all</option><option>tools</option><option>supplies</option></select></label>
<button>Search</button></form>'''
                    elif not post and step == 'results' and state['task'] == 'search':
                        state['search_valid'] = query == {'q': [state['values'][0]], 'category': [state['values'][1]]}
                        body = (f'<h1>Results</h1><a href="{root}/item">{state["values"][0]} {state["values"][1]}</a>'
                                if state['search_valid'] else '<h1>No matching results</h1>')
                    elif not post and step == 'item' and state['task'] == 'search' and state['search_valid']:
                        body = f'<h1>Item details</h1><a href="{root}/navigation">Specifications</a>'
                    elif not post and state['task'] == 'form' and step == 'start':
                        body = f'<h1>Samples</h1><a href="{root}/request">Sample request</a>'
                    elif not post and state['task'] == 'form' and step == 'request':
                        body = f'''<h1>Sample request</h1><form method="post" action="{root}/submit">
<label>Name <input name="name" required></label><label>Email <input name="email" type="email" required></label>
<label>Notes <textarea name="notes"></textarea></label><label>Delivery <select name="delivery">
<option>mail</option><option>pickup</option></select></label>
<label><input type="checkbox" name="confirm" value="yes">I confirm</label><button>Request sample</button></form>'''
                    elif post and step == 'submit' and state['task'] == 'form':
                        expected = dict(zip(('name', 'email', 'notes'), ([v] for v in state['values'])))
                        expected.update(delivery=['pickup'], confirm=['yes'])
                        state['form_valid'] = query == expected
                        body = (f'<a href="{root}/receipt">View navigation receipt</a>' if state['form_valid']
                                else '<h1>Invalid sample request</h1>')
                    elif not post and step in pages:
                        title, target, label = pages[step]
                        body = f'<h1>{title}</h1><a href="{root}/{target}">{label}</a>'
                    elif not post and step == 'receipt' and (
                            state['task'] == 'navigation' or state.get('search_valid') or state.get('form_valid')):
                        state['receipt_page_served'] = True
                        receipt = state['receipt']
                        body = f'''<h1 id="result">Navigation complete</h1>
<p>Receipt: {receipt}</p>
<script>requestAnimationFrame(() => {{
if (document.querySelector('#result').textContent === 'Navigation complete')
fetch('{root}/visible', {{method:'POST'}});
}});
addEventListener('pagehide', () => navigator.sendBeacon('{root}/left', ''));
</script>'''
                    elif post and step == 'left':
                        state['confirmation_dom_observed'] = False
                        body = 'ok'
                    elif post and step == 'visible':
                        state['confirmation_dom_observed'] = True
                        state['visible_at'] = time.monotonic()
                        body = 'ok'
                    if body is None:
                        self.send_error(404)
                        return
                payload = ('<!doctype html><meta charset="utf-8"><title>Jcode isolated browser fixture</title>' + body).encode()
                self.send_response(200)
                self.send_header('Content-Type', 'text/html; charset=utf-8')
                self.send_header('Cache-Control', 'no-store')
                self.send_header('Content-Length', str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def add(self, task="navigation", phase="discovery"):
        token = secrets.token_hex(12)
        with self.lock:
            self.trials[token] = {'task': task, 'phase': phase, 'values': TASKS[task][phase],
                                  'search_valid': False, 'form_valid': False, 'receipt': secrets.token_hex(5), 'requests': [],
                                  'receipt_page_served': False, 'confirmation_dom_observed': False}
        return token, f'http://127.0.0.1:{self.server.server_port}/{token}/start'

    def state(self, token):
        with self.lock:
            return json.loads(json.dumps(self.trials[token]))

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()


def server_outcome(state):
    expected = {'navigation': ['start', 'guides', 'browser', 'navigation', 'receipt'],
                'search': ['start', 'results', 'item', 'navigation', 'receipt'],
                'form': ['start', 'request', 'submit', 'receipt']}[state['task']]
    cursor = 0
    for request in state['requests']:
        if cursor < len(expected) and request['step'] == expected[cursor]:
            cursor += 1
    valid_fields = (state['task'] == 'navigation' or
                    state['task'] == 'search' and state['search_valid'] or
                    state['task'] == 'form' and state['form_valid'])
    return bool(cursor == len(expected) and state['receipt_page_served'] and valid_fields)
