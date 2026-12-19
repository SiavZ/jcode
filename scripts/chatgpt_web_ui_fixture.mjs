// Purpose: Assemble the production UI scripts and provide a simulated DOM, clock, transcript and event stream.
// Invariants: Run evaluations against supplied page and network doubles and retain fixture-specific state across calls.
// Outbound module/file tree:
// scripts/chatgpt_web_ui_fixture.mjs
// ├── crates/jcode-base/src/provider/chatgpt_web_stream.js
// ├── crates/jcode-base/src/provider/chatgpt_web_ui.js
// ├── external: node:fs [test]
// └── scripts/fixtures/chatgpt_web_stream_v1.sse
// Inbound consuming file tree:
// scripts/chatgpt_web_ui_fixture.mjs
// └── scripts/test_chatgpt_web_ui.mjs
import { readFileSync } from 'node:fs';

export const streamFixture = readFileSync(new URL('./fixtures/chatgpt_web_stream_v1.sse', import.meta.url), 'utf8');

export const source = ['chatgpt_web_stream.js', 'chatgpt_web_ui.js']
  .map(file => readFileSync(new URL(`../crates/jcode-base/src/provider/${file}`, import.meta.url), 'utf8'))
  .join('\n');

class Element {
  constructor(tag, attrs = {}, text = '', children = []) {
    this.tagName = tag.toUpperCase();
    this.attrs = { ...attrs };
    this.text = text;
    this.children = children;
    this.disabled = false;
    this.hidden = false;
    for (const child of children) child.parentElement = this;
  }
  get innerText() { return this.text || this.children.map(c => c.innerText).join('\n'); }
  get textContent() { return this.innerText; }
  get id() { return this.attrs.id || ''; }
  get dataset() { return Object.fromEntries(Object.entries(this.attrs).filter(([k]) => k.startsWith('data-')).map(([k,v]) => [k.slice(5).replace(/-([a-z])/g, (_,c) => c.toUpperCase()), v])); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  setAttribute(k,v) { this.attrs[k] = String(v); }
  hasAttribute(k) { return k in this.attrs; }
  matches(selector) {
    return selector.split(',').some(part => {
      part = part.trim();
      if (part.startsWith('#')) return this.id === part.slice(1);
      const tag = part.match(/^[a-z]+/i)?.[0];
      if (tag && this.tagName !== tag.toUpperCase()) return false;
      const attrs = [...part.matchAll(/\[([^=\]^]+)(\^?=)?(?:["']?([^\]"']*)["']?)?\]/g)];
      return attrs.length + (tag ? 1 : 0) > 0 && attrs.every(([,k,op,v]) => !op ? this.hasAttribute(k) : op === '^=' ? (this.getAttribute(k) ?? '').startsWith(v) : this.getAttribute(k) === v);
    });
  }
  closest(sel) { for (let e=this; e; e=e.parentElement) if (e.matches(sel)) return e; return null; }
  querySelectorAll(sel) { return this.children.flatMap(c => [...(c.matches(sel) ? [c] : []), ...c.querySelectorAll(sel)]); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  getClientRects() { return this.hidden ? [] : [{}]; }
  getBoundingClientRect() { return { width: this.hidden ? 0 : 100, height: this.hidden ? 0 : 30 }; }
  focus() {}
  click() { this.onClick?.(); }
  dispatchEvent(e) { this.onKey?.(e); return true; }
}

function fixture({ temporary=true, hiddenDuplicate=false, locked=false, wrongSelection=false, clickCannotClose=false, ignoreTriggerClicks=0, signedOut=false, accessDialog=false, temporaryNotice=false } = {}) {
  const labels = ['GPT-6', 'GPT-5.6 Sol', 'GPT-5.5'];
  let selected = 'GPT-6';
  const powers = {
    'GPT-6': { labels:['Instant','Medium','High','Extra High','Pro'], min:0, index:1 },
    'GPT-5.6 Sol': { labels:['Medium','High','Extra High','Pro'], min:2, index:5 },
    'GPT-5.5': { labels:['High','Extra High'], min:5, index:5 },
  };
  const current = () => powers[selected];
  // The legacy attribute aliases Extra High/Pro, independent of true Power labels.
  const aliases = {Instant:'none',Medium:'medium',High:'high','Extra High':'max',Pro:'medium'};
  const trigger = new Element('button', { 'aria-label':'Select ChatGPT model', 'data-selected-reasoning-effort':'medium' }, 'Medium');
  const renderTrigger = () => `${selected === 'GPT-6' ? '' : selected === 'GPT-5.6 Sol' ? '5.6 ' : '5.5 '}${current().labels[current().index-current().min]}`;
  const desc = new Element('span', { id:'power-status', role:'status' }, 'Medium, 2 of 5.');
  const thumb = new Element('span', { role:'slider', 'aria-valuemin':'0', 'aria-valuemax':'4', 'aria-valuenow':'1', 'aria-hidden':'true' });
  const power = new Element('div', { 'data-reasoning-slider':'true', 'aria-describedby':'power-status', role:'menuitem' }, '', [thumb]);
  const renderPower = () => {
    const {labels,min,index} = current();
    thumb.setAttribute('aria-valuemin',min);
    thumb.setAttribute('aria-valuemax',min+labels.length-1);
    thumb.setAttribute('aria-valuenow',index);
    trigger.setAttribute('data-selected-reasoning-effort',aliases[labels[index-min]]);
    trigger.text = renderTrigger();
    desc.text = `${labels[index-min]}, ${index-min+1} of ${labels.length}.`;
  };
  power.onKey = e => { const state=current(); state.index=Math.max(state.min,Math.min(state.min+state.labels.length-1,state.index+(e.key === 'ArrowRight' ? 1 : -1))); renderPower(); };
  const rows = labels.map(label => new Element('div', { role:'menuitemradio', 'aria-checked': String(label === selected), ...(locked && label === 'GPT-5.6 Sol' ? {'aria-disabled':'true', 'aria-describedby':'locked'} : {}) }, label));
  for (const row of rows) row.onClick = () => { if (!wrongSelection) { selected=row.text; for(const other of rows) other.setAttribute('aria-checked', String(other===row)); renderPower(); } close(); };
  const simple = new Element('div', { 'data-active':'true', 'aria-hidden':'false' }, '', []);
  const advanced = new Element('div', { 'data-active':'false', 'aria-hidden':'true', inert:'' }, '', rows);
  const toggle = new Element('div', { 'data-model-picker-view-toggle':'true' }, 'Select model');
  simple.children=[toggle,desc,power]; for(const e of simple.children)e.parentElement=simple;
  const menu = new Element('div', {role:'menu'}, '', [simple,advanced]); menu.hidden=true;
  const update = active => { for(const [e,on] of [[simple,active==='simple'],[advanced,active==='advanced']]) { e.setAttribute('aria-hidden', String(!on)); e.setAttribute('data-active',String(on)); if(on)delete e.attrs.inert;else e.attrs.inert=''; } };
  const close = () => { menu.hidden=true; trigger.setAttribute('aria-expanded','false'); simple.setAttribute('data-active','false');advanced.setAttribute('data-active','false'); };
  menu.onKey=e=>{ if(e.key==='Escape')close(); };
  let triggerClicks = 0;
  trigger.onClick=() => { triggerClicks++; if(triggerClicks<=ignoreTriggerClicks) return; if(menu.hidden){ menu.hidden=false;trigger.setAttribute('aria-expanded','true');update('simple'); } else if(!clickCannotClose)close(); };
  toggle.onClick=()=>update('advanced');
  const editor = new Element('div', {contenteditable:'true',role:'textbox','data-composer-markdown':''}, 'diagnostic');
  const submit = new Element('button', {type:'submit','aria-label':'Send'});
  let submits = 0; submit.onClick=()=>submits++;
  const temporaryButton = new Element('button',{'aria-label':'Turn off temporary chat'});
  temporaryButton.hidden = !temporary;
  const main = new Element('main', {}, '', [trigger,editor,submit,...(temporary||temporaryNotice?[temporaryButton]:[])]);
  const login = new Element('button',{},'Log in'); login.hidden=!signedOut;
  const access = new Element('div',{role:'dialog'},'Choose your workspace'); access.hidden=!accessDialog;
  const proceed = new Element('button',{},'Continue');
  const notice = new Element('div',{role:'dialog'},"Temporary Chat won't appear in conversation history",[proceed]); notice.hidden=!temporaryNotice;
  let noticeAccepts=0; proceed.onClick=()=>{noticeAccepts++;notice.hidden=true;temporaryButton.hidden=false;};
  const extra = hiddenDuplicate ? [new Element('div', {'aria-hidden':'true'}, '', [new Element('div',{role:'menuitemradio','aria-checked':'true'},'GPT-999')])] : [];
  const body = new Element('body', {}, '', [main,menu,new Element('span',{id:'locked'},'Locked, opens access options'),login,access,notice, ...extra]);
  const document = { body, querySelectorAll: sel => body.querySelectorAll(sel), querySelector: sel=>body.querySelector(sel), getElementById:id=>body.querySelector(`#${id}`), addEventListener() {},
    createRange: () => ({ selectNodeContents() {} }), execCommand: () => { editor.text=''; editor.children=[]; return true; } };
  return { document, rows, power, thumb, trigger, main, menu, editor, submit, close, login, access, powers, selected:()=>selected, submits:()=>submits, noticeAccepts:()=>noticeAccepts, triggerClicks:()=>triggerClicks };
}

async function run(request, f, options = {}) {
  let now = 0;
  const globals = options.globals || {};
  const location = { hostname:'chatgpt.com', pathname: options.pathname || '/' };
  return await new Function('request','document','location','KeyboardEvent','setTimeout','globalThis','Date','getSelection','DataTransfer','ClipboardEvent','TextDecoder','Response',source)(request,f.document,location,class {constructor(type,options){this.type=type;Object.assign(this,options);}}, (cb, ms) => {now += options.elapsedPerDelay ?? ms; options.onDelay?.(globals); cb();return 0;}, globals, {now:()=>now},
    () => ({ removeAllRanges() {}, addRange() {} }),
    class { constructor() { this.data = {}; } setData(type, value) { this.data[type] = value; } getData(type) { return this.data[type] ?? ''; } },
    class { constructor(type, options) { this.type = type; Object.assign(this, options); } },
    TextDecoder, Response);
}

function conversation(turn, { temporary = true } = {}) {
  const mapping = {};
  let parent = null;
  turn.forEach((message, index) => { const id = `n${index}`; mapping[id] = { parent, message }; parent = id; });
  return { is_temporary_chat: temporary, current_node: parent, mapping };
}
const said = (role, text, extra = {}) => ({ author: { role }, recipient: 'all', status: 'finished_successfully', end_turn: null, content: { content_type: 'text', parts: [text] }, ...extra });
function backend(data) {
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url, init });
    if (url === '/api/auth/session') return { ok: true, status: 200, json: async () => ({ accessToken: 'token' }) };
    return { ok: true, status: 200, json: async () => data };
  };
  return { fetch, calls };
}

export { Element, fixture, run, conversation, said, backend };
