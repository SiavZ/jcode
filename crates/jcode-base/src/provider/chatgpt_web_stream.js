// Purpose: Interpret owned temporary-chat transcript and stream events for the UI bridge.
// Invariants: Correlate updates with the requested turn and retain message order across incremental patches. Reject mismatched pending submissions.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_stream.js
// ├── external: ChatGPT [runtime]
// └── external: browser Web APIs [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web_stream.js
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_ui.js
// ├── scripts/chatgpt_web_debug.mjs
// └── scripts/chatgpt_web_ui_fixture.mjs
// ChatGPT's built-in shell, which runs on OpenAI's remote machine. jcode
// runs the same command locally instead (see chatgpt_web/sandbox.rs).
function isSandboxExec(m) { return m?.role === 'assistant' && m.recipient === 'container.exec' && m.type === 'code'; }
// Visible text written before index `end`, then the sandbox call itself.
function sandboxCallOf(messages, end, code) {
  const before = messages.slice(0, end).filter(m => m.role === 'assistant' && m.recipient === 'all' && m.type === 'text' && m.text.trim()).map(m => m.text);
  return { tool: messages[end].recipient, code, before };
}
// The rendered DOM is lossy: markdown hides backslashes, and ChatGPT can
// render wrapped markup such as <escape>...</escape> as an empty message.
// Read the owned conversation's raw assistant text from the same-origin
// backend instead. The session token never leaves the page.
async function transcript(key) {
  // The stream names its conversation. A dropped stream can leave the tab
  // without /c/<id> in its URL, so fall back to the id the stream gave.
  const streamed = globalThis.__jcodeChatGptWebStream?.turns.filter(t => t.key === key).at(-1)?.conversationId;
  const id = location.pathname.match(/^\/c\/([0-9a-f-]{36})$/i)?.[1] || (/^[0-9a-f-]{36}$/i.test(streamed || '') ? streamed : null);
  if (!id) return { available: false, reason: 'the owned tab has no conversation id yet' };
  // jcode reads the unmasked transcript; the page sees the placeholder.
  const fetch = globalThis.__jcodeChatGptWebStream?.original || globalThis.fetch;
  const session = await (await fetch('/api/auth/session', { credentials: 'same-origin' })).json();
  if (!session?.accessToken) return { available: false, reason: 'no ChatGPT session token' };
  const response = await fetch(`/backend-api/conversation/${id}`, { credentials: 'same-origin', headers: { authorization: `Bearer ${session.accessToken}` } });
  if (!response.ok) return { available: false, reason: `conversation request failed with HTTP ${response.status}` };
  const data = await response.json();
  const chain = [];
  for (let node = data.current_node, guard = 0; node && data.mapping?.[node] && guard < 10_000; node = data.mapping[node].parent, guard++) chain.push(data.mapping[node].message);
  chain.reverse();
  const turn = chain.slice(chain.findLastIndex(m => m?.author?.role === 'user') + 1).filter(Boolean);
  const assistant = turn.filter(m => m.author?.role === 'assistant');
  const texts = assistant.filter(m => (m.recipient ?? 'all') === 'all' && m.content?.content_type === 'text')
    .map(m => (m.content.parts || []).filter(part => typeof part === 'string').join('')).filter(text => text.trim());
  const last = turn.at(-1);
  const flat = turn.map(m => ({ role: m.author?.role, recipient: m.recipient ?? 'all', type: m.content?.content_type, text: (m.content?.parts || []).filter(part => typeof part === 'string').join('') }));
  const callIndex = flat.findIndex(isSandboxExec);
  return { available: true, temporary: data.is_temporary_chat === true, texts,
    sandboxCall: callIndex < 0 ? null : sandboxCallOf(flat, callIndex, String(turn[callIndex].content.text ?? '')),
    complete: last?.author?.role === 'assistant' && last.end_turn === true && last.status === 'finished_successfully',
    builtin: [...new Set(assistant.map(m => m.recipient).filter(r => r && r !== 'all'))],
    shape: replyShape(assistant.map(m => [m.content?.content_type, m.recipient ?? 'all', m.status, m.metadata?.finish_details?.type,
      (m.content?.parts || []).filter(part => typeof part === 'string').join('').length])) };
}
// Content-free summary of the reply messages, for errors about empty answers.
function replyShape(messages) {
  return messages.map(([type, recipient, status, finish, chars]) =>
    [type || '?', recipient && recipient !== 'all' ? `to ${recipient}` : null, status, finish, `${chars} chars`].filter(Boolean).join(' ')).join('; ');
}
// Live view of the owned turn's own network stream. The page still sends
// the request itself (with its own sentinel checks); jcode only reads a tee
// of the response. Decodes the v1 delta encoding into per-message state.
function armStream(key) {
  if (typeof key !== 'string' || !key.startsWith('jcode-')) throw Error('ChatGPT stream capture lacks its owned turn key');
  const net = (globalThis.__jcodeChatGptWebStream ??= { key: null, original: null, turns: [], pending: null });
  if (!net.original) {
    net.original = globalThis.fetch;
    globalThis.fetch = async function (input, init) {
      const url = typeof input === 'string' ? input : input?.url || String(input);
      const method = (init?.method || input?.method || 'GET').toUpperCase();
      const isTurn = method === 'POST' && /\/backend-api\/f\/conversation(\?|$)/.test(url);
      let substituted = null;
      let mask = null;
      if (isTurn && net.pending) {
        // Swap jcode's exact prompt into the page's own send, so the page
        // still mints its sentinel headers. Fail closed: an unexpected body
        // shape aborts the send rather than submitting the placeholder.
        const pending = net.pending;
        net.pending = null;
        try {
          if (typeof init?.body !== 'string') throw Error('unexpected ChatGPT send body type');
          const body = JSON.parse(init.body);
          const messages = Array.isArray(body.messages) ? body.messages : [];
          const user = messages.length === 1 ? messages[0] : null;
          if (!user || user.author?.role !== 'user' || user.content?.content_type !== 'text' || !Array.isArray(user.content.parts) || user.content.parts.length !== 1) {
            throw Error('unexpected ChatGPT send body shape');
          }
          if (typeof user.content.parts[0] !== 'string' || user.content.parts[0].trim() !== pending.placeholder.trim()) throw Error('ChatGPT send did not carry the owned placeholder');
          user.content.parts = [pending.text];
          // Pick the exact model and thinking level in the request itself.
          // The page's picker shows only part of the account's catalog.
          if (pending.route) {
            body.model = pending.route.slug;
            if (pending.route.effort) body.thinking_effort = pending.route.effort;
            else delete body.thinking_effort;
          }
          init = { ...init, body: JSON.stringify(body) };
          let hash = 2166136261;
          for (let index = 0; index < pending.text.length; index++) hash = Math.imul(hash ^ pending.text.charCodeAt(index), 16777619);
          substituted = { key: pending.key, length: pending.text.length, hash: hash >>> 0, model: body.model || '', thinkingEffort: body.thinking_effort || '' };
          // The page must never render jcode's prompt: its Markdown renderer
          // can stall for minutes on one long line, which freezes the tab.
          mask = { text: pending.text, placeholder: pending.placeholder };
          net.mask = mask;
        } catch (error) {
          // Nothing was sent. Record why, so jcode can fall back safely.
          net.sendError = { key: pending.key, message: String(error?.message || error) };
          throw error;
        }
      }
      let response;
      try {
        response = await net.original.call(this ?? globalThis, input, init);
      } catch (error) {
        // A failed response does not prove the server missed this POST.
        // Report the transport failure; the caller must not blindly resend.
        if (substituted) net.fetchError = { key: substituted.key, message: String(error?.message || error) };
        throw error;
      }
      // Conversation reads, resumed streams (/f/conversation/resume) and
      // background (Pro) turns re-deliver the echoed prompt outside the send.
      if (!isTurn && net.mask && response.ok && /\/backend-api\//.test(url)) {
        const type = response.headers?.get?.('content-type') || '';
        if (type.includes('event-stream') && response.body) return new Response(response.body.pipeThrough(maskStream(net.mask)), { status: response.status, statusText: response.statusText, headers: response.headers });
        if (type.includes('json')) return maskedResponse(response, await response.text(), net.mask);
      }
      if (!isTurn || !response.body || !net.key) return response;
      const turn = { key: net.key, status: response.status, substituted, buffer: '', events: 0, messages: {}, order: [], lastPath: null, current: null, done: false, error: null, started: Date.now(), firstToken: null };
      net.turns.push(turn);
      const [mine, theirs] = response.body.tee();
      (async () => {
        const reader = mine.getReader();
        const decoder = new TextDecoder();
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          turn.buffer += decoder.decode(value, { stream: true });
          let end;
          while ((end = turn.buffer.indexOf('\n\n')) >= 0) {
            const block = turn.buffer.slice(0, end);
            turn.buffer = turn.buffer.slice(end + 2);
            for (const line of block.split('\n')) if (line.startsWith('data: ')) applyStreamData(turn, line.slice(6));
          }
        }
        turn.done = true;
        if (turn.status !== 200 && !turn.error) turn.error = `HTTP ${turn.status}: ${turn.buffer.slice(0, 300)}`;
      })().catch(error => {
        // The page's copy or the connection dropped (navigation, network
        // change, page abort). ChatGPT keeps generating server-side, so
        // this is not a rejection: the transcript holds the answer.
        if (!turn.done && !turn.error) { turn.interrupted = String(error?.message || error); turn.done = true; }
      });
      const pageBody = mask ? theirs.pipeThrough(maskStream(mask)) : theirs;
      return new Response(pageBody, { status: response.status, statusText: response.statusText, headers: response.headers });
    };
    net.wrapper = globalThis.fetch;
    // Background (Pro) turns also reach the page over a WebSocket topic.
    const { MessageEvent: Message, WebSocket: Socket } = globalThis;
    const data = Message && Socket && Object.getOwnPropertyDescriptor(Message.prototype, 'data');
    if (data?.get) Object.defineProperty(Message.prototype, 'data', { ...data, get() {
      const value = data.get.call(this);
      return net.mask && typeof value === 'string' && this.target instanceof Socket ? maskText(value, net.mask) : value;
    } });
  }
  net.key = key;
  return { armed: true };
}
// Replaces every string equal to jcode's prompt with its placeholder.
function maskValue(value, mask, nesting, depth = 0) {
  if (typeof value === 'string') { const masked = maskText(value, mask, nesting); return { value: masked, changed: masked !== value }; }
  if (!value || typeof value !== 'object' || depth > 64) return { value, changed: false };
  let changed = false;
  for (const key of Object.keys(value)) {
    const result = maskValue(value[key], mask, nesting, depth + 1);
    if (result.changed) { value[key] = result.value; changed = true; }
  }
  return { value, changed };
}
// The prompt arrives as a JSON value, in an SSE block, or inside a string
// that itself holds JSON or SSE (WebSocket frames wrap encoded stream items).
// Text that may contain the prompt is at least as long as it.
function maskText(text, mask, nesting = 0) {
  if (typeof text !== 'string' || text.length < mask.text.length || nesting > 3) return text;
  if (text === mask.text) return mask.placeholder;
  const head = text.trimStart()[0];
  if (head === '{' || head === '[') {
    try {
      const result = maskValue(JSON.parse(text), mask, nesting + 1);
      return result.changed ? JSON.stringify(result.value) : text;
    } catch { return text; }
  }
  if (!text.includes('data: ')) return text;
  return text.split('\n').map(line => line.startsWith('data: ') ? `data: ${maskText(line.slice(6), mask, nesting + 1)}` : line).join('\n');
}
// The page's copy of the turn stream, with the echoed prompt masked.
function maskStream(mask) {
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();
  let buffer = '';
  return new TransformStream({
    transform(chunk, controller) {
      buffer += decoder.decode(chunk, { stream: true });
      let end, out = '';
      while ((end = buffer.indexOf('\n\n')) >= 0) {
        out += maskText(buffer.slice(0, end), mask) + '\n\n';
        buffer = buffer.slice(end + 2);
      }
      if (out) controller.enqueue(encoder.encode(out));
    },
    flush(controller) {
      buffer += decoder.decode();
      if (buffer) controller.enqueue(encoder.encode(maskText(buffer, mask)));
    },
  });
}
function maskedResponse(response, text, mask) {
  const headers = new Headers(response.headers);
  headers.delete('content-length');
  headers.delete('content-encoding');
  return new Response(maskText(text, mask), { status: response.status, statusText: response.statusText, headers });
}
function armSend(key, text, placeholder, route) {
  if (typeof text !== 'string' || !text) throw Error('Refusing to arm an empty ChatGPT prompt');
  if (typeof placeholder !== 'string' || !placeholder.trim()) throw Error('ChatGPT send substitution lacks its placeholder');
  if (route != null && (typeof route.slug !== 'string' || !/^[a-z0-9][a-z0-9.-]{0,63}$/.test(route.slug)
    || (route.effort != null && !/^[a-z]{1,16}$/.test(route.effort)))) throw Error('ChatGPT send route is invalid');
  armStream(key);
  const net = globalThis.__jcodeChatGptWebStream;
  net.sendError = null;
  net.pending = { key, text, placeholder, route: route ?? null };
  return { armed: true, length: text.length };
}
function applyStreamData(turn, data) {
  if (data === '[DONE]') { turn.done = true; return; }
  let event;
  try { event = JSON.parse(data); } catch { return; }
  if (!event || typeof event !== 'object') return;
  turn.events++;
  // The server reports a failed turn as {message:null, error:"..."}.
  if (typeof event.error === 'string' && event.error && !event.type) { turn.error = event.error; return; }
  if (typeof event.conversation_id === 'string' && !turn.conversationId) turn.conversationId = event.conversation_id;
  if (event.type) {
    if (event.type === 'message_stream_complete') turn.done = true;
    if (event.error) turn.error = String(event.error);
    return;
  }
  const apply = (op, path, value) => {
    const message = turn.current;
    if (path === '' || (value && typeof value === 'object' && value.message && !path)) {
      const m = value?.message;
      if (!m?.id) return;
      if (!turn.messages[m.id]) turn.order.push(m.id);
      turn.messages[m.id] = { role: m.author?.role, recipient: m.recipient ?? 'all', channel: m.channel ?? null, type: m.content?.content_type,
        text: (m.content?.parts || []).filter(p => typeof p === 'string').join(''), status: m.status, endTurn: m.end_turn, finish: m.metadata?.finish_details?.type ?? null,
        code: m.content?.content_type === 'code' ? String(m.content.text ?? '') : null };
      // The server reports which model and thinking level actually ran.
      const meta = m.metadata || {};
      if (m.author?.role !== 'user') {
        const served = meta.resolved_model_slug || meta.model_slug;
        if (typeof served === 'string' && served) turn.served = served;
        if (typeof meta.thinking_effort === 'string' && meta.thinking_effort) turn.servedEffort = meta.thinking_effort;
      }
      turn.current = m.id;
      if (value.error) turn.error = String(value.error);
      return;
    }
    const entry = message && turn.messages[message];
    if (!entry || !path) return;
    turn.lastPath = path;
    if (/^\/message\/content\/parts\/0$/.test(path)) {
      entry.text = op === 'replace' ? String(value ?? '') : entry.text + String(value ?? '');
      if (entry.role === 'assistant' && entry.text && !turn.firstToken) turn.firstToken = Date.now();
    } else if (path === '/message/content/text' && entry.code != null) {
      entry.code = op === 'replace' ? String(value ?? '') : entry.code + String(value ?? '');
    } else if (path === '/message/status' && op === 'replace') entry.status = value;
    else if (path === '/message/end_turn' && op === 'replace') entry.endTurn = value;
  };
  const run = item => {
    if (!item || typeof item !== 'object') return;
    const op = item.o || 'append';
    if (op === 'patch' && Array.isArray(item.v)) { item.v.forEach(run); return; }
    apply(op, item.p ?? (typeof item.v === 'string' ? turn.lastPath : ''), item.v);
  };
  if (Array.isArray(event.v)) event.v.forEach(run);
  else if (event.o === 'patch' && Array.isArray(event.v)) event.v.forEach(run);
  else if (typeof event.v === 'string' && !event.p) apply('append', turn.lastPath, event.v);
  else run(event);
}
